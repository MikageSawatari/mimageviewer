use super::*;
use crate::assigned_route::{AssignmentInput, Unavailable};

pub(super) struct CachedRow {
    pub(super) action: RingActionId,
    pub(super) result: Result<String, Unavailable>,
    label: String,
    #[cfg(test)]
    search: String,
    place: String,
    pub(super) accessible: String,
    #[cfg(test)]
    category: &'static str,
    screen: Screen,
    equivalents: Vec<RingActionId>,
}
impl CachedRow {
    pub(super) fn matches(&self, current: Option<&RingActionId>) -> bool {
        current.is_some_and(|a| self.equivalents.contains(a))
    }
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
    let combo = ui
        .allocate_ui_with_layout(
            egui::vec2(width, 32.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_size(egui::vec2(width, 32.0));
                ui.set_max_width(width);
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
            },
        )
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

/// Virtual rows inside the owning pane's single ScrollArea.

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
            #[cfg(test)]
            let owner = row_owner::key(&action, screen);
            #[cfg(test)]
            let alias = owner.map(|k| k.menu_search_alias()).unwrap_or("");
            #[cfg(test)]
            let description = owner.map(KeyAction::description).unwrap_or("");
            #[cfg(test)]
            let search = format!(
                "{} {} {} {}",
                label,
                action.label_for_context(route::legacy_context(screen)),
                alias,
                description
            )
            .to_lowercase();
            #[cfg(test)]
            let category = category(&action, screen);
            CachedRow {
                equivalents: vec![action.clone()],
                screen,
                action,
                result,
                accessible: label.clone(),
                label,
                #[cfg(test)]
                search,
                place: String::new(),
                #[cfg(test)]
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
#[cfg(test)]
fn candidate_matches(row: &CachedRow, query: &str, category_query: &str) -> bool {
    row.search.contains(query) && (category_query.is_empty() || row.category == category_query)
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
