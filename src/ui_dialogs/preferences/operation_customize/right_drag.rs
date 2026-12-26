use super::*;
use crate::ring_shortcut::RightDragMode;

// Same surfaces as current_right_drag_context and the page overview guide.
pub(super) fn right_drag_context(screen: Screen) -> RightDragContext {
    if screen.is_edit() {
        RightDragContext::EditMode
    } else {
        match screen {
            Screen::Grid => RightDragContext::Grid,
            Screen::Video => RightDragContext::VideoFullscreen,
            _ => RightDragContext::ImageFullscreen,
        }
    }
}

pub(super) fn right_drag_status(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    screens: &[Screen],
    wanted: RightDragMode,
    compact: bool,
) {
    right_drag_status_for_selection(ui, state, screens, screens, wanted, compact);
}

/// This is availability of the assigned input; routing still checks the action.
pub(super) fn input_works(
    settings: &crate::settings::Settings,
    screen: Screen,
    kind: route::AssignmentInput,
) -> bool {
    use route::AssignmentInput::*;
    match kind {
        MouseButton => true,
        Gesture => {
            settings
                .ring_shortcuts
                .right_drag_mode(right_drag_context(screen))
                == RightDragMode::MouseGesture
        }
        Ring => {
            !screen.is_edit()
                && (settings.gamepad_enabled
                    || settings
                        .ring_shortcuts
                        .right_drag_mode(right_drag_context(screen))
                        == RightDragMode::RingShortcut)
        }
    }
}
pub(super) fn input_reason(
    settings: &crate::settings::Settings,
    screen: Screen,
    kind: route::AssignmentInput,
) -> Option<String> {
    if kind == route::AssignmentInput::MouseButton {
        return None;
    }
    let mode = settings
        .ring_shortcuts
        .right_drag_mode(right_drag_context(screen));
    let wanted = if kind == route::AssignmentInput::Gesture {
        RightDragMode::MouseGesture
    } else {
        RightDragMode::RingShortcut
    };
    if mode == wanted {
        return None;
    }
    if input_works(settings, screen, kind) {
        Some("右ドラッグでは働きません (パッドの X+方向では使えます)".into())
    } else {
        Some(format!(
            "右ドラッグが「{}」のため働きません",
            match mode {
                RightDragMode::MouseGesture => "ジェスチャ",
                RightDragMode::RingShortcut => "リング",
                _ => "未使用",
            }
        ))
    }
}

pub(super) fn right_drag_status_for_selection(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    screens: &[Screen],
    selected: &[Screen],
    wanted: RightDragMode,
    compact: bool,
) {
    let contexts: Vec<_> = RightDragContext::all()
        .iter()
        .copied()
        .filter(|c| {
            !(wanted == RightDragMode::RingShortcut && *c == RightDragContext::EditMode)
                && screens.iter().any(|&s| right_drag_context(s) == *c)
        })
        .collect();
    if contexts.is_empty() {
        return;
    }
    let chosen: Vec<_> = contexts
        .iter()
        .copied()
        .filter(|c| selected.iter().any(|&s| right_drag_context(s) == *c))
        .collect();
    let gesture = wanted == RightDragMode::MouseGesture;
    let purpose = if gesture {
        "ジェスチャ"
    } else {
        "リング"
    };
    let other = if gesture {
        "リング"
    } else {
        "ジェスチャ"
    };
    let kind = if gesture {
        route::AssignmentInput::Gesture
    } else {
        route::AssignmentInput::Ring
    };
    let used = chosen
        .iter()
        .filter(|&&c| state.settings.ring_shortcuts.right_drag_mode(c) == wanted)
        .count();
    let pad = !gesture && state.settings.gamepad_enabled;
    let conflict = chosen.iter().any(|&c| {
        let mode = state.settings.ring_shortcuts.right_drag_mode(c);
        mode != wanted
            && matches!(
                mode,
                RightDragMode::MouseGesture | RightDragMode::RingShortcut
            )
    });
    let make_message = |used: usize, total: usize, conflict: bool, pad: bool| {
        let mut message = if used == total {
            "右ドラッグで使えます".into()
        } else if used == 0 {
            "右ドラッグでは働きません".to_owned()
        } else {
            "右ドラッグで働かない画面があります".to_owned()
        };
        if pad && !gesture && used != total {
            message.push_str(" (パッドの X+方向では使えます)");
        }
        if !compact && used != total {
            message.push_str(&format!("。下で「{purpose}」を選ぶと使えます"));
            if conflict {
                message.push_str(&format!(
                    "。切り替えた画面では、右ドラッグの{other}は働かなくなります"
                ));
            }
        }
        message
    };
    let width = point_width(ui.available_width(), false);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let text = if chosen.is_empty() {
        String::new()
    } else {
        make_message(used, chosen.len(), conflict, pad)
    };
    let messages: Vec<_> = (0..3)
        .flat_map(|used| [false, true].map(|conflict| make_message(used, 2, conflict, pad)))
        .collect();
    let status_width = if compact {
        point_width(
            messages
                .iter()
                .map(|text| {
                    ui.painter()
                        .layout_no_wrap(text.clone(), font.clone(), ui.visuals().text_color())
                        .size()
                        .x
                })
                .fold(0.0, f32::max),
            true,
        )
        .min(width)
    } else {
        width
    };
    let height = point_width(
        messages
            .iter()
            .map(|text| {
                ui.painter()
                    .layout(
                        text.clone(),
                        font.clone(),
                        ui.visuals().text_color(),
                        status_width,
                    )
                    .size()
                    .y
            })
            .fold(0.0, f32::max),
        true,
    );
    let unavailable = selected
        .iter()
        .any(|&screen| !input_works(&state.settings, screen, kind));
    let color = if unavailable {
        ui.visuals().warn_fg_color
    } else {
        ui.visuals().text_color()
    };
    let names: Vec<_> = contexts
        .iter()
        .map(|&c| {
            if c == RightDragContext::EditMode {
                "編集画面"
            } else if c == RightDragContext::ImageFullscreen
                && state.assignment_screens.contains(&Screen::PageOverview)
            {
                "画像・ページ一覧"
            } else {
                c.label()
            }
        })
        .collect();
    let measure = |text: &str| {
        ui.painter()
            .layout_no_wrap(text.into(), font.clone(), ui.visuals().text_color())
            .size()
    };
    let natural_name_widths: Vec<_> = names
        .iter()
        .map(|name| point_width(measure(name).x, true).min(width))
        .collect();
    let name_width = natural_name_widths.iter().copied().fold(0.0, f32::max);
    let choices = [
        (RightDragMode::Disabled, "未使用"),
        (RightDragMode::MouseGesture, "ジェスチャ"),
        (RightDragMode::RingShortcut, "リング"),
    ];
    let button_width = point_width(
        choices
            .iter()
            .map(|(_, n)| measure(n).x)
            .fold(0.0, f32::max)
            + 2.0 * ui.spacing().button_padding.x,
        true,
    );
    let row_height = (choices
        .iter()
        .map(|(_, n)| measure(n).y)
        .fold(0.0, f32::max)
        + 2.0 * ui.spacing().button_padding.y)
        .max(ui.spacing().interact_size.y);
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            egui::Id::unique("operation_right_drag_metrics"),
            (ui.spacing().item_spacing, row_height),
        )
    });
    let spacing = ui.spacing().item_spacing.x;
    let draw_status = |ui: &mut egui::Ui| {
        let (_, rect) = ui.allocate_space(egui::vec2(status_width, height.max(row_height)));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.add(egui::Label::new(egui::RichText::new(&text).color(color)).wrap());
    };
    let mut draw_group = |ui: &mut egui::Ui, index: usize| {
        let name_width = if compact {
            natural_name_widths[index]
        } else {
            name_width
        };
        let group_width =
            point_width(name_width + 3.0 * button_width + 3.0 * spacing, true).min(width);
        let (_, rect) = ui.allocate_space(egui::vec2(group_width, row_height));
        if !chosen.contains(&contexts[index]) {
            return;
        }
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        child.spacing_mut().item_spacing.x = spacing;
        left_centered_label(
            &mut child,
            egui::vec2(name_width, row_height),
            egui::Label::new(names[index]).truncate(),
        );
        let bw = point_width(
            ((group_width - name_width - 3.0 * spacing) / 3.0).max(0.0),
            false,
        );
        for (mode, label) in &choices {
            let current = state
                .settings
                .ring_shortcuts
                .right_drag_mode(contexts[index]);
            let enabled = state.operation_edit.proposal().is_none()
                && !(contexts[index] == RightDragContext::EditMode
                    && *mode == RightDragMode::RingShortcut);
            let (_, button_rect) = child.allocate_space(egui::vec2(bw, row_height));
            let mut button_ui = child.new_child(egui::UiBuilder::new().max_rect(button_rect));
            if !enabled {
                button_ui.disable();
            }
            let response = button_ui.put(
                button_rect,
                egui::Button::new(*label)
                    .selected(current == *mode)
                    .truncate()
                    .frame(true),
            );
            access(
                &response,
                format!("{} / 右ドラッグ: {}", names[index], label),
            );
            let clicked = response.clicked();
            response.on_hover_text(*label).on_disabled_hover_text(
                if contexts[index] == RightDragContext::EditMode
                    && *mode == RightDragMode::RingShortcut
                {
                    "編集画面ではリングを使いません"
                } else {
                    *label
                },
            );
            if clicked && current != *mode {
                state.operation_view.peer_notice = None;
                state
                    .settings
                    .ring_shortcuts
                    .set_right_drag_mode(contexts[index], mode.clone());
            }
        }
    };
    if compact {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = spacing.max(16.0);
            draw_status(ui);
            for index in 0..contexts.len() {
                draw_group(ui, index);
            }
        });
    } else {
        draw_status(ui);
        for index in 0..contexts.len() {
            ui.horizontal(|ui| draw_group(ui, index));
        }
    }
    if contexts.contains(&RightDragContext::EditMode) {
        ui.add_visible(
            chosen.contains(&RightDragContext::EditMode),
            egui::Label::new(
                "編集画面でジェスチャに使うと、消しゴム・隠蔽加工では右クリックで確定できません",
            ),
        );
    }
}
