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
    let selected_contexts: Vec<_> = contexts
        .iter()
        .copied()
        .filter(|c| selected.iter().any(|&s| right_drag_context(s) == *c))
        .collect();
    let used = selected_contexts
        .iter()
        .filter(|&&c| state.settings.ring_shortcuts.right_drag_mode(c) == wanted)
        .count();
    let unavailable = used != selected_contexts.len();
    let conflict = selected_contexts.iter().any(|&c| {
        matches!(
            state.settings.ring_shortcuts.right_drag_mode(c),
            RightDragMode::MouseGesture | RightDragMode::RingShortcut
        ) && state.settings.ring_shortcuts.right_drag_mode(c) != wanted
    });
    let messages = [
        "右ドラッグで使えます".to_owned(),
        format!("今は働きません。下のボタンで右ドラッグを{purpose}に使えます"),
        format!("今は働かない画面があります。下のボタンで右ドラッグを{purpose}に使えます"),
        format!(
            "今は働きません。下のボタンで切り替えると、その画面では右ドラッグの{other}が働かなくなります"
        ),
        format!(
            "今は働かない画面があります。下のボタンで切り替えると、その画面では右ドラッグの{other}が働かなくなります"
        ),
    ];
    let index = if !unavailable {
        0
    } else if conflict {
        if used == 0 { 3 } else { 4 }
    } else if used == 0 {
        1
    } else {
        2
    };
    let width = point_width(ui.available_width(), false);
    let font = egui::TextStyle::Body.resolve(ui.style());
    let text_height = |ui: &egui::Ui, text: &str| {
        ui.painter()
            .layout(
                text.to_owned(),
                font.clone(),
                ui.visuals().text_color(),
                width,
            )
            .size()
            .y
    };
    if !compact {
        let height = point_width(
            messages
                .iter()
                .map(|text| text_height(ui, text))
                .fold(0.0, f32::max),
            true,
        );
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
        {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            let ui = &mut child;
            let color = if unavailable {
                ui.visuals().warn_fg_color
            } else {
                ui.visuals().text_color()
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(if selected_contexts.is_empty() {
                        ""
                    } else {
                        &messages[index]
                    })
                    .color(color),
                )
                .wrap(),
            );
        }
    }
    let buttons: Vec<_> = contexts
        .iter()
        .copied()
        .map(|context| {
            let name = if context == RightDragContext::EditMode {
                "編集画面"
            } else if context == RightDragContext::ImageFullscreen
                && state.assignment_screens.contains(&Screen::PageOverview)
            {
                "画像・ページ一覧"
            } else {
                context.label()
            };
            let labels = [
                format!("{name}: {purpose}に使用中"),
                format!("{name}: 未使用 → {purpose}に使う"),
                format!("{name}: {other}をやめて{purpose}に使う"),
            ];
            (context, labels)
        })
        .collect();
    let button_font = egui::TextStyle::Button.resolve(ui.style());
    let text_height = buttons
        .iter()
        .flat_map(|(_, labels)| labels)
        .map(|text| {
            ui.painter()
                .layout_no_wrap(text.clone(), button_font.clone(), ui.visuals().text_color())
                .size()
                .y
        })
        .fold(0.0_f32, f32::max);
    let row_height =
        (text_height + 2.0 * ui.spacing().button_padding.y).max(ui.spacing().interact_size.y);
    #[cfg(test)]
    ui.ctx().data_mut(|d| {
        d.insert_temp(
            egui::Id::unique("operation_right_drag_metrics"),
            (ui.spacing().item_spacing, row_height),
        )
    });
    let prefix_width = point_width(
        ui.painter()
            .layout_no_wrap(
                "右ドラッグ:".into(),
                font.clone(),
                ui.visuals().text_color(),
            )
            .size()
            .x,
        true,
    )
    .min(width);
    ui.horizontal_wrapped(|ui| {
        left_centered_label(
            ui,
            egui::vec2(prefix_width, row_height),
            egui::Label::new("右ドラッグ:")
                .truncate()
                .halign(egui::Align::Min),
        );
        if compact {
            let states = ["使えます", "今は働きません", "働かない画面があります"];
            let label = if selected_contexts.is_empty() {
                ""
            } else {
                states[if !unavailable {
                    0
                } else if used == 0 {
                    1
                } else {
                    2
                }]
            };
            let status_width = point_width(
                states
                    .iter()
                    .map(|text| {
                        ui.painter()
                            .layout_no_wrap(
                                (*text).to_owned(),
                                font.clone(),
                                ui.visuals().text_color(),
                            )
                            .size()
                            .x
                    })
                    .fold(0.0, f32::max),
                true,
            )
            .min(width);
            let color = if unavailable {
                ui.visuals().warn_fg_color
            } else {
                ui.visuals().text_color()
            };
            left_centered_label(
                ui,
                egui::vec2(status_width, row_height),
                egui::Label::new(egui::RichText::new(label).color(color)).truncate(),
            )
            .on_hover_text(label);
        }
        for (context, labels) in &buttons {
            let context = *context;
            let current = state.settings.ring_shortcuts.right_drag_mode(context);
            let index = if current == wanted {
                0
            } else if matches!(current, RightDragMode::Disabled | RightDragMode::Unknown(_)) {
                1
            } else {
                2
            };
            let font = egui::TextStyle::Button.resolve(ui.style());
            let button_width = point_width(
                labels
                    .iter()
                    .map(|text| {
                        ui.painter()
                            .layout_no_wrap(text.clone(), font.clone(), ui.visuals().text_color())
                            .size()
                            .x
                    })
                    .fold(0.0, f32::max)
                    + 2.0 * ui.spacing().button_padding.x,
                true,
            )
            .min(width);
            if !selected_contexts.contains(&context) {
                ui.allocate_space(egui::vec2(button_width, row_height));
                continue;
            }
            let (_, rect) = ui.allocate_space(egui::vec2(button_width, row_height));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            if index == 0 || state.operation_edit.proposal().is_some() {
                child.disable();
            }
            let response = child.put(
                rect,
                egui::Button::new(&labels[index]).truncate().frame(true),
            );
            let clicked = response.clicked();
            response
                .on_hover_text(&labels[index])
                .on_disabled_hover_text(&labels[index]);
            if clicked {
                state.operation_view.peer_notice = None;
                state
                    .settings
                    .ring_shortcuts
                    .set_right_drag_mode(context, wanted.clone());
            }
        }
    });
    if contexts.contains(&RightDragContext::EditMode) {
        ui.add_visible(
            selected_contexts.contains(&RightDragContext::EditMode),
            egui::Label::new(
                "編集画面でジェスチャに使うと、消しゴム・隠蔽加工では右クリックで確定できません",
            ),
        );
    }
}
