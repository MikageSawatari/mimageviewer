use super::*;
use crate::assigned_route::{AssignmentInput, Unavailable};
use std::sync::Arc;
pub(crate) struct Cache {
    screen: Screen,
    input: AssignmentInput,
    opened: &'static [Screen],
    grouped: bool,
    edit_common: bool,
    rows: Arc<Vec<CachedRow>>,
}
pub(super) struct CachedRow {
    pub(super) action: RingActionId,
    pub(super) result: Result<String, Unavailable>,
    label: String,
    search: String,
    place: String,
    pub(super) accessible: String,
    category: &'static str,
    screen: Screen,
    equivalents: Vec<RingActionId>,
}
impl CachedRow {
    pub(super) fn matches(&self, current: Option<&RingActionId>) -> bool {
        current.is_some_and(|a| self.equivalents.contains(a))
    }
}
/// Ordering belongs to the selected input and destination, not the settings revision.
/// A changed current value moves only the marker until the destination changes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CandidateOrder {
    target: model::CandidateTarget,
    input: Input,
    first: Option<RingActionId>,
}
pub(super) fn remember_target(
    state: &mut PreferencesState,
    target: model::CandidateTarget,
    input: &Input,
    current: Option<&RingActionId>,
) {
    if state
        .operation_view
        .candidate_order
        .as_ref()
        .is_some_and(|order| order.target == target && order.input == *input)
    {
        return;
    }
    let inherited = match target {
        model::CandidateTarget::Screen(screen)
            if screen.is_added()
                && matches!(input, Input::Button(_) | Input::Ring(_) | Input::Gesture(_)) =>
        {
            model::resolved(
                &state.settings.ring_shortcuts,
                screen,
                input,
                state.assignment_screens,
            )
            .source
                != route::AssignmentSource::Screen
        }
        _ => false,
    };
    state.operation_view.candidate_order = Some(CandidateOrder {
        target,
        input: input.clone(),
        first: current
            .filter(|a| **a != RingActionId::None && !inherited)
            .cloned(),
    });
}

pub const CATEGORIES: &[&str] = &[
    "移動",
    "表示",
    "見開き",
    "再生",
    "補正",
    "ファイル",
    "タグと評価",
    "本とコレクション",
    "場所",
    "ウィンドウ",
    "編集",
    "スクリプト",
];
pub fn category(action: &RingActionId, screen: Screen) -> &'static str {
    if let RingActionId::Key(k) = action {
        return k.assignment_category();
    }
    row_owner::key(action, screen)
        .map(|k| k.assignment_category())
        .unwrap_or_else(|| action.assignment_category())
}
pub(super) fn combo_width(ui: &egui::Ui, text: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(
            text.to_owned(),
            egui::TextStyle::Button.resolve(ui.style()),
            ui.visuals().text_color(),
        )
        .size()
        .x
        + ui.spacing().icon_width
        + ui.spacing().item_spacing.x
        + ui.spacing().button_padding.x * 2.0
        + 8.0
}
pub(super) fn category_width(ui: &egui::Ui) -> f32 {
    combo_width(ui, "分類: 本とコレクション")
}
pub fn category_filter(ui: &mut egui::Ui, value: &mut String, id: &str) {
    let width = category_width(ui);
    let combo = filter_slot(ui, width, |ui| {
        egui::ComboBox::from_id_salt(id)
            .width(width)
            .truncate()
            .selected_text(format!(
                "分類: {}",
                if value.is_empty() {
                    "すべて"
                } else {
                    value.as_str()
                }
            ))
            .show_ui(ui, |ui| {
                ui.selectable_value(value, String::new(), "すべて");
                for &c in CATEGORIES {
                    ui.selectable_value(value, c.into(), c);
                }
            })
    })
    .inner;
    crate::ui_helpers::set_accessibility_label_with(&combo.response, || {
        "分類で絞り込む".to_owned()
    });
}
pub fn inventory(
    screen: Screen,
    input: AssignmentInput,
    opened: &[Screen],
) -> Vec<(RingActionId, Result<String, Unavailable>)> {
    let context = route::legacy_context(screen);
    let mut actions = RingActionId::available_for_context(context);
    actions.extend(
        KeyAction::all()
            .iter()
            .copied()
            .filter(|k| k.is_user_facing())
            .map(RingActionId::Key),
    );
    let mut result = Vec::new();
    for action in actions {
        let action = route::canonical(action, screen, input);
        if result.iter().any(|(a, _)| *a == action) {
            continue;
        }
        let r = route::assigned_route(&action, screen, input, opened);
        if matches!(
            r.selectable,
            Err(Unavailable::Unconnected | Unavailable::Unknown)
        ) {
            continue;
        }
        let reason = r.selectable.map(|()| {
            r.execution
                .map(|r| r.condition.inline_message().to_owned())
                .unwrap_or_else(|r| r.message())
        });
        result.push((action, reason));
    }
    // The Grid/Fs command families describe the same command in different contexts.
    // Keep the receiver for this screen; do not duplicate it as an unavailable alias.
    let family = |key: KeyAction| {
        key.ini_name()
            .strip_prefix("Grid")
            .or_else(|| key.ini_name().strip_prefix("Fs"))
            .unwrap_or(key.ini_name())
    };
    let selectable_families: Vec<_> = result
        .iter()
        .filter(|(_, r)| r.is_ok())
        .filter_map(|(a, _)| row_owner::key(a, screen))
        .map(family)
        .collect();
    result.retain(|(a, r)| {
        r.is_ok() || !matches!(a,RingActionId::Key(k) if selectable_families.contains(&family(*k)))
    });
    result
}
pub fn draw(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    target: impl Into<model::CandidateTarget>,
    input: &Input,
    current: Option<&RingActionId>,
    inherit: Option<String>,
) -> Option<Option<RingActionId>> {
    let target = target.into();
    remember_target(state, target, input, current);
    ui.push_id(
        (
            "assignment_candidates",
            target.screen(),
            target == model::CandidateTarget::Grouped,
            target == model::CandidateTarget::EditCommon,
            input.label(),
        ),
        |ui| draw_target(ui, state, target, input, current, inherit),
    )
    .inner
}
fn draw_target(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    target: model::CandidateTarget,
    input: &Input,
    current: Option<&RingActionId>,
    inherit: Option<String>,
) -> Option<Option<RingActionId>> {
    let screen = target.screen();
    let assignment_name = |screen, grouped, action: &str| {
        if target == model::CandidateTarget::EditCommon {
            format!("編集画面で共通に割り当てる: {action}")
        } else {
            self::assignment_name(screen, grouped, action)
        }
    };
    let grouped = target == model::CandidateTarget::Grouped;
    let edit_common = target == model::CandidateTarget::EditCommon;
    let cached = state.operation_view.candidates.as_ref().filter(|c| {
        c.screen == screen
            && c.input == input.kind()
            && c.opened == state.assignment_screens
            && c.grouped == grouped
            && c.edit_common == edit_common
    });
    let candidates = if let Some(c) = cached {
        Arc::clone(&c.rows)
    } else {
        let rows = Arc::new(build_rows(target, input.kind(), state.assignment_screens));
        state.operation_view.candidates = Some(Cache {
            screen,
            input: input.kind(),
            opened: state.assignment_screens,
            grouped,
            edit_common,
            rows: Arc::clone(&rows),
        });
        rows
    };
    ui.horizontal_wrapped(|ui| {
        let response = filter_slot(ui, 190.0, |ui| {
            crate::ime_focus::add_singleline(
                ui,
                &mut state.operation_view.filters.candidate_search,
                None,
                |edit| edit.desired_width(190.0).hint_text("操作の名前で検索"),
            )
        })
        .inner;
        access(&response, "割り当て候補を検索");
        category_filter(
            ui,
            &mut state.operation_view.filters.candidate_category,
            "assignment_candidate_category",
        );
        ui.menu_button("選べない操作と理由", |ui| {
            let query = state
                .operation_view
                .filters
                .candidate_search
                .trim()
                .to_lowercase();
            let category_query = &state.operation_view.filters.candidate_category;
            for row in candidates
                .iter()
                .filter(|row| row.result.is_err() && candidate_matches(row, &query, category_query))
            {
                if let Err(reason) = &row.result {
                    ui.weak(format!("{}: {}", row.accessible, reason.message()));
                }
            }
        });
    });
    let mut selected = None;
    if let Some(label) = inherit {
        if ui.button(format!("元の動作 ({label})")).clicked() {
            selected = Some(None);
        }
    }
    table_header_cells(
        ui,
        &[
            Cell::new("操作", 0.54).inset(16.0),
            Cell::new("分類", 0.24),
            Cell::new("今のキー", 0.22),
        ],
    );
    if target.allows(&RingActionId::None, input, state.assignment_screens) {
        let registered = model::accepts_none(&state.settings.ring_shortcuts, target, input);
        let response = ui
            .add_enabled_ui(registered, |ui| {
                candidate_row(
                    ui,
                    "none",
                    current == Some(&RingActionId::None),
                    false,
                    &assignment_name(screen, grouped, "なし"),
                    None,
                    if current == Some(&RingActionId::None) {
                        "今の設定: なし"
                    } else {
                        "なし"
                    },
                    "",
                    "",
                )
            })
            .inner;
        if response.clicked() && registered {
            selected = Some(Some(RingActionId::None));
        }
        response.on_disabled_hover_text(
            "登録した行がない形には「なし」を設定できません。操作を選んで登録してください",
        );
    }
    let keymap = state.command_keymap();
    let query = state
        .operation_view
        .filters
        .candidate_search
        .trim()
        .to_lowercase();
    let category_query = &state.operation_view.filters.candidate_category;
    let mut available: Vec<_> = candidates
        .iter()
        .filter(|row| {
            row.action != RingActionId::None
                && ((row.result.is_ok()
                    && target.allows(&row.action, input, state.assignment_screens))
                    || !query.is_empty())
                && candidate_matches(row, &query, category_query)
        })
        .collect();
    let first = state
        .operation_view
        .candidate_order
        .as_ref()
        .and_then(|order| order.first.clone());
    available.sort_by_key(|row| !row.matches(first.as_ref()));
    let grouping = query.is_empty()
        && state
            .operation_view
            .filters
            .candidate_key_search
            .trim()
            .is_empty();
    let arranged = families::arrange(
        &available,
        |row| {
            if grouping && !row.matches(first.as_ref()) {
                row_owner::key(&row.action, row.screen)
            } else {
                None
            }
        },
        &state.operation_view.open_families,
    );
    virtual_rows(ui, arranged.len(), row_step(ui), |ui, range| {
        for index in range {
            let index = match &arranged[index] {
                families::Entry::Action(index) => *index,
                families::Entry::Family { id, members } => {
                    let title = crate::keymap::OPERATION_FAMILIES[*id].title;
                    let family = &crate::keymap::OPERATION_FAMILIES[*id];
                    let keys: Vec<_> = members
                        .iter()
                        .filter_map(|&index| {
                            let row = available[index];
                            row_owner::key(&row.action, row.screen)
                        })
                        .collect();
                    let count: usize = keys
                        .iter()
                        .map(|&key| keymap.keymap.chord_labels(key).len())
                        .sum();
                    let conflict = keymap.conflicts.iter().any(|c| {
                        keys.contains(&c.action)
                            || c.other_action.is_some_and(|key| keys.contains(&key))
                    });
                    let description = format!(
                        "キー割り当て: {count} 件{}",
                        if conflict {
                            " / キーの重なりがあります"
                        } else {
                            ""
                        }
                    );
                    let count = if count == 0 {
                        String::new()
                    } else {
                        format!("{count} 件")
                    };
                    families::header(
                        ui,
                        state,
                        *id,
                        members.iter().any(|&i| available[i].matches(current)),
                        &[
                            Cell::new(title, 0.54)
                                .inset(16.0)
                                .suffix(Some(family.actions[0].context().description())),
                            Cell::new(family.actions[0].assignment_category(), 0.24),
                            Cell::new(&count, 0.22),
                        ],
                        &description,
                        false,
                    );
                    continue;
                }
            };
            let row = available[index];
            let row_screen = row.screen;
            let action = &row.action;
            let result = &row.result;
            let reason = result.as_ref().err().map(|r| r.message());
            let condition = result
                .as_ref()
                .map(|s| s.as_str())
                .unwrap_or_else(|_| reason.as_deref().unwrap_or_default());
            let label = &row.label;
            let label = if row.matches(current) {
                format!("今の設定: {label}")
            } else {
                row.label.clone()
            };
            let keys = if grouped {
                // The row stands for three screens, whose keys can differ.
                let mut labels: Vec<String> = Vec::new();
                for key in model::PRIMARY
                    .iter()
                    .filter_map(|&s| row_owner::key(action, s))
                {
                    for label in keymap.keymap.chord_labels(key) {
                        if !labels.contains(&label) {
                            labels.push(label);
                        }
                    }
                }
                labels.join(" / ")
            } else {
                row_owner::key(action, row_screen)
                    .map(|k| keymap.keymap.chord_labels(k).join(" / "))
                    .unwrap_or_default()
            };
            let place = row.place.as_str();
            let condition = if (grouped && result.is_ok()) || condition.is_empty() {
                place.to_owned()
            } else if place.is_empty() {
                condition.to_owned()
            } else {
                format!("{place} / {condition}")
            };
            let selectable =
                result.is_ok() && target.allows(action, input, state.assignment_screens);
            let response = ui
                .add_enabled_ui(selectable, |ui| {
                    candidate_row(
                        ui,
                        action.as_str(),
                        row.matches(current),
                        grouping
                            && !row.matches(first.as_ref())
                            && row_owner::key(action, row_screen)
                                .and_then(crate::keymap::operation_family)
                                .is_some(),
                        &assignment_name(screen, grouped, &row.accessible),
                        (!condition.is_empty()).then_some(condition.as_str()),
                        &label,
                        row.category,
                        &keys,
                    )
                })
                .inner;
            let clicked = response.clicked() && selectable;
            let hover = if grouped {
                model::PRIMARY
                    .iter()
                    .map(|&s| {
                        let a = route::canonical(action.clone(), s, input.kind());
                        let r =
                            route::assigned_route(&a, s, input.kind(), state.assignment_screens);
                        let detail = match r.selectable {
                            Err(e) => e.message(),
                            Ok(()) => r
                                .execution
                                .map(|r| r.condition.message().to_owned())
                                .unwrap_or_else(|e| e.message()),
                        };
                        format!(
                            "{}: {}",
                            s.label(),
                            if detail.is_empty() {
                                "使えます"
                            } else {
                                &detail
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                format!("{} / {}", label, condition)
            };
            let tooltip = format!(
                "{}\n{}",
                hover,
                controls::ring_action_detail_label(action, route::legacy_context(row_screen))
            );
            if selectable {
                response.on_hover_text(tooltip);
            } else {
                response.on_disabled_hover_text(tooltip);
            }
            if clicked {
                selected = Some(Some(action.clone()));
            }
        }
    });
    selected
}

pub fn draw_keys(ui: &mut egui::Ui, state: &mut PreferencesState) -> Option<KeyAction> {
    ui.horizontal_wrapped(|ui| {
        let response = filter_slot(ui, 190.0, |ui| {
            crate::ime_focus::add_singleline(
                ui,
                &mut state.operation_view.filters.candidate_search,
                None,
                |e| e.desired_width(190.0).hint_text("操作の名前で検索"),
            )
        })
        .inner;
        access(&response, "キーに追加する操作を検索");
        let key = crate::ime_focus::add_singleline(
            ui,
            &mut state.operation_view.filters.candidate_key_search,
            None,
            |e| e.desired_width(145.0).hint_text("今のキーで検索"),
        );
        access(&key, "候補を今のキーで検索");
        if ui.button("候補の検索をクリア").clicked() {
            state.operation_view.filters.candidate_search.clear();
            state.operation_view.filters.candidate_key_search.clear();
            state.operation_view.filters.candidate_category.clear();
        }

        category_filter(
            ui,
            &mut state.operation_view.filters.candidate_category,
            "key_candidate_category",
        );
        let combo_width = point_width(
            controls::key_assignment_context_filters()
                .iter()
                .map(|&c| {
                    combo_width(
                        ui,
                        &format!("画面: {}", operation_keyboard_context_filter_label(c)),
                    )
                })
                .fold(0.0_f32, f32::max),
            true,
        );
        let combo = egui::ComboBox::from_id_salt("key_candidate_context")
            .width(combo_width)
            .selected_text(format!(
                "画面: {}",
                operation_keyboard_context_filter_label(
                    state.operation_view.filters.candidate_context
                )
            ))
            .show_ui(ui, |ui| {
                for c in controls::key_assignment_context_filters() {
                    ui.selectable_value(
                        &mut state.operation_view.filters.candidate_context,
                        c,
                        operation_keyboard_context_filter_label(c),
                    );
                }
            })
            .response;
        crate::ui_helpers::set_accessibility_label_with(&combo, || {
            "キーを割り当てる画面".to_owned()
        });
    });
    let cache = state.command_keymap();
    let query = state
        .operation_view
        .filters
        .candidate_search
        .trim()
        .to_lowercase();
    let actions: Vec<_> = KeyAction::all()
        .iter()
        .copied()
        .filter(|a| {
            a.is_user_facing()
                && (state
                    .operation_view
                    .filters
                    .candidate_key_search
                    .trim()
                    .is_empty()
                    || cache.keymap.chord_labels(*a).iter().any(|k| {
                        k.to_lowercase().contains(
                            &state
                                .operation_view
                                .filters
                                .candidate_key_search
                                .trim()
                                .to_lowercase(),
                        )
                    }))
                && operation_keyboard_context_filter_matches(
                    state.operation_view.filters.candidate_context,
                    a.context(),
                )
                && (state.operation_view.filters.candidate_category.is_empty()
                    || a.assignment_category() == state.operation_view.filters.candidate_category)
                && controls::command_matches_query(*a, &query)
        })
        .collect();
    let mut selected = None;
    table_header(ui, &[("操作", 0.54), ("分類", 0.24), ("今のキー", 0.22)]);
    let grouping = query.is_empty()
        && state
            .operation_view
            .filters
            .candidate_key_search
            .trim()
            .is_empty();
    let arranged = families::arrange(
        &actions,
        |a| grouping.then_some(*a),
        &state.operation_view.open_families,
    );
    virtual_rows(ui, arranged.len(), row_step(ui), |ui, range| {
        for index in range {
            let index = match &arranged[index] {
                families::Entry::Action(index) => *index,
                families::Entry::Family { id, members } => {
                    let family = &crate::keymap::OPERATION_FAMILIES[*id];
                    let count: usize = family
                        .actions
                        .iter()
                        .map(|&key| cache.keymap.chord_labels(key).len())
                        .sum();
                    let conflict = cache.conflicts.iter().any(|c| {
                        family.actions.contains(&c.action)
                            || c.other_action
                                .is_some_and(|key| family.actions.contains(&key))
                    });
                    let description = format!(
                        "キー割り当て: {count} 件{}",
                        if conflict {
                            " / キーの重なりがあります"
                        } else {
                            ""
                        }
                    );
                    let count = if count == 0 {
                        String::new()
                    } else {
                        format!("{count} 件")
                    };
                    families::header(
                        ui,
                        state,
                        *id,
                        false,
                        &[
                            Cell::new(family.title, 0.54)
                                .inset(16.0)
                                .suffix(Some(family.actions[0].context().description())),
                            Cell::new(family.actions[0].assignment_category(), 0.24),
                            Cell::new(&count, 0.22),
                        ],
                        &description,
                        false,
                    );
                    continue;
                }
            };
            let a = actions[index];
            let label = row_owner::key_label(a);
            let keys = cache.keymap.chord_labels(a).join(" / ");
            let chord = crate::keymap::parse_chord_for_action(
                KeyAction::GlobalOpenFolder,
                &state.operation_view.key_input,
            )
            .ok()
            .flatten();
            let status = key_status::candidate_state(&cache.keymap, a, chord);
            let suffix = format!(
                "{}{}",
                a.context().description(),
                status
                    .map(|s| format!(" / {}", s.label()))
                    .unwrap_or_default()
            );
            let response = table_row(
                ui,
                ("key_candidate", a),
                &format!(
                    "キーに追加: {} / {}{}",
                    a.context().description(),
                    row_owner::key_label(a),
                    status
                        .map(|s| format!(" / {}", s.label()))
                        .unwrap_or_default()
                ),
                false,
                index % 2 == 1,
                &[
                    Cell::new(&label, 0.54).suffix(Some(&suffix)).inset(
                        if grouping && crate::keymap::operation_family(a).is_some() {
                            16.0
                        } else {
                            0.0
                        },
                    ),
                    Cell::new(a.assignment_category(), 0.24),
                    Cell::new(&keys, 0.22),
                ],
            );
            if response
                .on_hover_text(format!(
                    "{} / {}",
                    a.description(),
                    status.map_or("", |s| s.label())
                ))
                .clicked()
                && status != Some(key_status::CandidateState::Assigned)
            {
                selected = Some(a);
            }
        }
    });
    selected
}

/// Virtual rows inside the owning pane's single ScrollArea.
fn virtual_rows(
    ui: &mut egui::Ui,
    len: usize,
    height: f32,
    draw: impl FnOnce(&mut egui::Ui, std::ops::Range<usize>),
) {
    let top = ui.cursor().min.y;
    let start = (((ui.clip_rect().top() - top) / height).floor().max(0.0) as usize).min(len);
    let end = (((ui.clip_rect().bottom() - top) / height).ceil().max(0.0) as usize + 1)
        .min(len)
        .max(start);
    ui.add_space(start as f32 * height);
    draw(ui, start..end);
    ui.add_space((top + len as f32 * height - ui.cursor().min.y).max(0.0));
}

fn candidate_row(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    selected: bool,
    indented: bool,
    name: &str,
    suffix: Option<&str>,
    label: &str,
    category: &str,
    keys: &str,
) -> egui::Response {
    let response = table_row(
        ui,
        id,
        name,
        selected,
        false,
        &[
            Cell::new(label, 0.54)
                .suffix(suffix)
                .inset(if indented { 32.0 } else { 16.0 }),
            Cell::new(category, 0.24),
            Cell::new(keys, 0.22),
        ],
    );
    let center = egui::pos2(
        response.rect.left() + if indented { 26.0 } else { 10.0 },
        response.rect.center().y,
    );
    let color = if selected {
        ui.visuals().selection.stroke.color
    } else {
        ui.visuals().text_color()
    };
    ui.painter()
        .circle_stroke(center, 4.0, egui::Stroke::new(1.0, color));
    if selected {
        ui.painter().circle_filled(center, 2.0, color);
    }
    response
}

pub(super) fn assignment_name(screen: Screen, grouped: bool, action: impl AsRef<str>) -> String {
    let action = action.as_ref();
    if grouped {
        format!("まとめて割り当てる: {action}")
    } else {
        format!("{}に割り当てる: {action}", screen.label())
    }
}

pub(super) fn build_rows(
    target: model::CandidateTarget,
    input: AssignmentInput,
    opened: &[Screen],
) -> Vec<CachedRow> {
    let screen = target.screen();
    let edit_common = target == model::CandidateTarget::EditCommon;
    let grouped = target == model::CandidateTarget::Grouped;
    let mut values = inventory(screen, input, opened);
    if edit_common {
        let legacy = RingActionId::available_for_right_drag_context(RightDragContext::EditMode);
        values.retain(|(a, _)| legacy.contains(a));
        for (a, result) in &mut values {
            if result.is_ok() {
                let r = route::inherited_route(
                    a,
                    Screen::Erase,
                    route::AssignmentInput::Gesture,
                    opened,
                );
                if let Err(reason) = r.execution {
                    if reason != Unavailable::Unconnected {
                        *result = Ok(reason.message());
                    }
                }
            }
        }
    }
    if grouped {
        for &s in model::PRIMARY {
            for (a, result) in inventory(s, input, opened) {
                if result.is_ok() {
                    if let Some((_, old)) = values.iter_mut().find(|(old, _)| *old == a) {
                        *old = result;
                    } else {
                        values.push((a, result));
                    }
                }
            }
        }
    }
    cache_rows(values, target, input, opened)
}
fn cache_rows(
    values: Vec<(RingActionId, Result<String, Unavailable>)>,
    target: model::CandidateTarget,
    input: AssignmentInput,
    opened: &[Screen],
) -> Vec<CachedRow> {
    let mut rows: Vec<_> = values
        .into_iter()
        .map(|(action, result)| {
            let screen = row_owner::label_screen(&action, target, input, opened);
            let label = row_owner::label(&action, screen);
            let owner = row_owner::key(&action, screen);
            let alias = owner.map(|k| k.menu_search_alias()).unwrap_or("");
            let description = owner.map(KeyAction::description).unwrap_or("");
            let search = format!(
                "{} {} {} {}",
                label,
                action.label_for_context(route::legacy_context(screen)),
                alias,
                description
            )
            .to_lowercase();
            let category = category(&action, screen);
            CachedRow {
                equivalents: vec![action.clone()],
                screen,
                action,
                result,
                accessible: label.clone(),
                label,
                search,
                place: String::new(),
                category,
            }
        })
        .collect();
    if target == model::CandidateTarget::Grouped {
        rows = deduplicate_grouped(rows, input, opened);
    }
    let mut counts = std::collections::HashMap::new();
    for row in &rows {
        *counts.entry(row.label.clone()).or_insert(0usize) += 1;
    }
    for row in &mut rows {
        if counts[&row.label] > 1 {
            row.place = row_owner::key(&row.action, row.screen)
                .map(controls::key_action_context_label)
                .unwrap_or_else(|| route::legacy_context(row.screen).label())
                .trim_end_matches("モード")
                .to_owned();
            row.accessible = format!("{} / {}", row.label, row.place);
        }
    }
    rows
}
fn candidate_matches(row: &CachedRow, query: &str, category_query: &str) -> bool {
    row.search.contains(query) && (category_query.is_empty() || row.category == category_query)
}

#[cfg(test)]
mod order_tests {
    use super::*;

    #[test]
    fn order_tracks_full_destinations_and_keeps_none_mixed_and_inherited_values_unpromoted() {
        let mut s = PreferencesState::for_commit(
            &Settings::default(),
            #[cfg(windows)]
            &[],
        );
        s.assignment_screens = route::NEW_ASSIGNMENT_SCREENS;
        for input in [
            Input::Button(MouseButtonSlot::Back),
            Input::Button(MouseButtonSlot::Middle),
            Input::Ring(RingDirection::Up),
            Input::Ring(RingDirection::Down),
            Input::Gesture(vec![MouseGestureDirection::Up]),
            Input::Gesture(vec![MouseGestureDirection::Down]),
            Input::EditCommon(vec![MouseGestureDirection::Up]),
            Input::EditCommon(vec![MouseGestureDirection::Down]),
        ] {
            let target = if matches!(input, Input::EditCommon(_)) {
                model::CandidateTarget::EditCommon
            } else {
                Screen::Grid.into()
            };
            remember_target(&mut s, target, &input, Some(&RingActionId::MinimizeWindow));
            remember_target(&mut s, target, &input, Some(&RingActionId::ToggleMaximize));
            let order = s.operation_view.candidate_order.as_ref().unwrap();
            assert_eq!(order.target, target);
            assert_eq!(order.input, input);
            assert_eq!(order.first, Some(RingActionId::MinimizeWindow));
        }
        for (input, current) in [
            (Input::Button(MouseButtonSlot::Back), None),
            (
                Input::Button(MouseButtonSlot::Middle),
                Some(&RingActionId::None),
            ),
        ] {
            remember_target(&mut s, model::CandidateTarget::Grouped, &input, current);
            remember_target(
                &mut s,
                model::CandidateTarget::Grouped,
                &input,
                Some(&RingActionId::MinimizeWindow),
            );
            assert_eq!(
                s.operation_view.candidate_order.as_ref().unwrap().first,
                None
            );
        }
        for input in [
            Input::Button(MouseButtonSlot::Middle),
            Input::Gesture(vec![MouseGestureDirection::Up]),
        ] {
            let target = model::CandidateTarget::Screen(Screen::Crop);
            remember_target(&mut s, target, &input, Some(&RingActionId::ImageCopyPath));
            assert_eq!(
                s.operation_view.candidate_order.as_ref().unwrap().first,
                None
            );
            model::write(
                &mut s.settings.ring_shortcuts,
                Screen::Crop,
                &input,
                Some(RingActionId::ImageCopyPath),
            );
            s.refresh_operation_revision();
            remember_target(&mut s, target, &input, Some(&RingActionId::ImageCopyPath));
            assert_eq!(
                s.operation_view.candidate_order.as_ref().unwrap().first,
                None
            );
            remember_target(&mut s, model::CandidateTarget::Grouped, &input, None);
            remember_target(&mut s, target, &input, Some(&RingActionId::ImageCopyPath));
            assert_eq!(
                s.operation_view.candidate_order.as_ref().unwrap().first,
                Some(RingActionId::ImageCopyPath)
            );
        }
    }
}

#[cfg(test)]
mod cached_row_tests {
    use super::*;
    #[test]
    fn cached_rows_keep_labels_search_aliases_and_duplicate_places_together() {
        let rows = cache_rows(
            vec![
                (
                    RingActionId::Key(KeyAction::GridCopyEditBundle),
                    Ok(String::new()),
                ),
                (
                    RingActionId::Key(KeyAction::FsCopyEditBundle),
                    Ok(String::new()),
                ),
                (RingActionId::ImageSlideshow, Ok(String::new())),
            ],
            model::CandidateTarget::Screen(Screen::Image),
            AssignmentInput::MouseButton,
            route::NEW_ASSIGNMENT_SCREENS,
        );
        assert_eq!(rows[0].label, "編集内容をコピー");
        assert_eq!(rows[0].place, "一覧");
        assert_eq!(rows[1].place, "画像");
        assert_eq!(rows[0].accessible, "編集内容をコピー / 一覧");
        assert_eq!(rows[2].label, row_owner::key_label(KeyAction::FsSlideshow));
        assert!(candidate_matches(&rows[2], "スライドショー", ""));
        assert!(candidate_matches(
            &rows[2],
            &rows[2].label.to_lowercase(),
            ""
        ));
        assert!(!candidate_matches(&rows[2], "見つからない", ""));
        let grid = cache_rows(
            vec![(RingActionId::GridSelectAll, Ok(String::new()))],
            model::CandidateTarget::Screen(Screen::Grid),
            AssignmentInput::MouseButton,
            route::NEW_ASSIGNMENT_SCREENS,
        );
        assert!(candidate_matches(&grid[0], "チェック可能", ""));
        assert!(candidate_matches(&grid[0], "全チェック", ""));
    }
}

type Coverage = Vec<Option<RingActionId>>;
fn grouped_coverage(action: &RingActionId, input: AssignmentInput, opened: &[Screen]) -> Coverage {
    model::PRIMARY
        .iter()
        .map(|&screen| {
            let value = route::canonical(action.clone(), screen, input);
            route::assigned_route(&value, screen, input, opened)
                .selectable
                .is_ok()
                .then_some(value)
        })
        .collect()
}
fn grouped_relation(a: &Coverage, b: &Coverage) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering;
    let mut overlap = false;
    let mut a_subset = true;
    let mut b_subset = true;
    for (a, b) in a.iter().zip(b) {
        match (a, b) {
            (Some(a), Some(b)) => {
                if a != b {
                    return None;
                }
                overlap = true;
            }
            (Some(_), None) => a_subset = false,
            (None, Some(_)) => b_subset = false,
            _ => {}
        }
    }
    if !overlap {
        return None;
    }
    match (a_subset, b_subset) {
        (true, true) => Some(Ordering::Equal),
        (true, false) => Some(Ordering::Less),
        (false, true) => Some(Ordering::Greater),
        _ => None,
    }
}
fn deduplicate_grouped(
    mut rows: Vec<CachedRow>,
    input: AssignmentInput,
    opened: &[Screen],
) -> Vec<CachedRow> {
    use std::cmp::Ordering;
    let coverage: Vec<_> = rows
        .iter()
        .map(|row| {
            let coverage = grouped_coverage(&row.action, input, opened);
            coverage.iter().any(Option::is_some).then_some(coverage)
        })
        .collect();
    let mut keep = vec![true; rows.len()];
    for i in 0..rows.len() {
        if !keep[i] {
            continue;
        }
        for j in i + 1..rows.len() {
            if !keep[j] {
                continue;
            }
            let (Some(a), Some(b)) = (&coverage[i], &coverage[j]) else {
                continue;
            };
            match grouped_relation(a, b) {
                Some(Ordering::Less) => {
                    keep[i] = false;
                    break;
                }
                Some(Ordering::Equal) if rows[i].result.is_err() && rows[j].result.is_ok() => {
                    keep[i] = false;
                    break;
                }
                Some(Ordering::Equal | Ordering::Greater) => keep[j] = false,
                None => {}
            }
        }
    }
    for i in 0..rows.len() {
        if keep[i] {
            continue;
        }
        let Some(a) = &coverage[i] else {
            continue;
        };
        if let Some(j) = (0..rows.len()).find(|&j| {
            keep[j]
                && coverage[j].as_ref().is_some_and(|b| {
                    matches!(
                        grouped_relation(a, b),
                        Some(Ordering::Less | Ordering::Equal)
                    )
                })
        }) {
            let alias = rows[i].action.clone();
            rows[j].equivalents.push(alias);
        }
    }
    rows.into_iter()
        .enumerate()
        .filter_map(|(i, row)| keep[i].then_some(row))
        .collect()
}

#[cfg(test)]
mod grouped_relation_tests {
    use super::*;
    #[test]
    fn grouped_comparison_requires_overlap_agreement_and_containment() {
        use std::cmp::Ordering;
        let a = RingActionId::ImageHome;
        let b = RingActionId::ImageEnd;
        assert_eq!(
            grouped_relation(
                &vec![Some(a.clone()), None, None],
                &vec![Some(a.clone()), Some(b.clone()), None]
            ),
            Some(Ordering::Less)
        );
        assert_eq!(
            grouped_relation(
                &vec![Some(a.clone()), Some(b.clone()), None],
                &vec![None, Some(b.clone()), Some(a.clone())]
            ),
            None
        );
        assert_eq!(
            grouped_relation(
                &vec![Some(a.clone()), None, None],
                &vec![Some(b), None, None]
            ),
            None
        );
        assert_eq!(
            grouped_relation(
                &vec![Some(a.clone()), None, None],
                &vec![None, Some(a), None]
            ),
            None
        );
        assert_eq!(
            grouped_relation(&vec![None, None, None], &vec![None, None, None]),
            None
        );
    }
}

#[cfg(test)]
mod grouped_coverage_tests {
    use super::*;
    #[test]
    fn four_grouped_alias_pairs_cover_every_dropped_screen_for_buttons_rings_and_gestures() {
        for (narrow, broad) in [
            (
                RingActionId::ImageHome,
                RingActionId::Key(KeyAction::FsJumpFirst),
            ),
            (
                RingActionId::ImageEnd,
                RingActionId::Key(KeyAction::FsJumpLast),
            ),
            (
                RingActionId::ToggleDetachedViewer,
                RingActionId::Key(KeyAction::ToggleDetachedViewerMode),
            ),
            (
                RingActionId::ImageToggleMetadata,
                RingActionId::Key(KeyAction::FsToggleMetadata),
            ),
        ] {
            for input in AssignmentInput::all() {
                let a = grouped_coverage(&narrow, input, route::NEW_ASSIGNMENT_SCREENS);
                let b = grouped_coverage(&broad, input, route::NEW_ASSIGNMENT_SCREENS);
                assert!(a.iter().any(Option::is_some), "{narrow:?}/{input:?}");
                for (screen, (a, b)) in model::PRIMARY.iter().zip(a.iter().zip(&b)) {
                    if a.is_some() {
                        assert_eq!(a, b, "{narrow:?}/{broad:?}/{input:?}/{screen:?}");
                    }
                }
                assert!(matches!(
                    grouped_relation(&a, &b),
                    Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
                ));
                let rows = build_rows(
                    model::CandidateTarget::Grouped,
                    input,
                    route::NEW_ASSIGNMENT_SCREENS,
                );
                let rows: Vec<_> = rows
                    .iter()
                    .filter(|r| r.matches(Some(&narrow)) || r.matches(Some(&broad)))
                    .collect();
                assert_eq!(rows.len(), 1, "{narrow:?}/{broad:?}/{input:?}");
                let kept = grouped_coverage(&rows[0].action, input, route::NEW_ASSIGNMENT_SCREENS);
                for (a, kept) in a.iter().zip(&kept) {
                    if a.is_some() {
                        assert_eq!(a, kept);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod grouped_selectable_preference_tests {
    use super::*;
    #[test]
    fn grouped_equal_coverage_prefers_selectable_rows_in_either_inventory_order() {
        for (old, key) in [
            (RingActionId::ToggleMaximize, KeyAction::GridToggleMaximize),
            (
                RingActionId::CloseMainWindow,
                KeyAction::GridCloseMainWindow,
            ),
            (
                RingActionId::GridOpenSelectedAsPage,
                KeyAction::GridOpenSelectedAsPage,
            ),
        ] {
            for input in AssignmentInput::all() {
                for reverse in [false, true] {
                    let mut values = vec![
                        (
                            RingActionId::Key(key),
                            Err(Unavailable::WrongScreen(Screen::Grid)),
                        ),
                        (old.clone(), Ok(String::new())),
                    ];
                    if reverse {
                        values.reverse();
                    }
                    let rows = cache_rows(
                        values,
                        model::CandidateTarget::Grouped,
                        input,
                        route::NEW_ASSIGNMENT_SCREENS,
                    );
                    assert_eq!(rows.len(), 1, "{old:?}/{input:?}/{reverse}");
                    assert!(rows[0].result.is_ok());
                    assert_eq!(rows[0].action, old);
                    assert!(rows[0].matches(Some(&RingActionId::Key(key))));
                }
            }
        }
    }
}
