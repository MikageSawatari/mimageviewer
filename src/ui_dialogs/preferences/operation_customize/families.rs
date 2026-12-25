use super::*;
use std::collections::BTreeSet;
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Entry {
    Action(usize),
    Family { id: usize, members: Vec<usize> },
}
/// Preserve the first member's position; callers can exclude a pinned current row.
pub(super) fn arrange<T>(
    rows: &[T],
    action: impl Fn(&T) -> Option<KeyAction>,
    open: &BTreeSet<usize>,
) -> Vec<Entry> {
    let ids: Vec<_> = rows
        .iter()
        .map(|row| action(row).and_then(crate::keymap::operation_family))
        .collect();
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for (index, id) in ids.iter().copied().enumerate() {
        if let Some(id) = id {
            if !seen.insert(id) {
                continue;
            }
            let members: Vec<_> = ids
                .iter()
                .enumerate()
                .filter_map(|(i, &value)| (value == Some(id)).then_some(i))
                .collect();
            result.push(Entry::Family {
                id,
                members: members.clone(),
            });
            if open.contains(&id) {
                result.extend(members.into_iter().map(Entry::Action));
            }
        } else {
            result.push(Entry::Action(index));
        }
    }
    result
}
pub(super) fn header(
    ui: &mut egui::Ui,
    state: &mut PreferencesState,
    id: usize,
    selected: bool,
    cells: &[Cell<'_>],
    description: &str,
) {
    let family = &crate::keymap::OPERATION_FAMILIES[id];
    let open = state.operation_view.open_families.contains(&id);
    let place = family.actions[0].context().description();
    let name = format!(
        "{}{}を{}",
        family.title,
        place,
        if open { "閉じる" } else { "開く" }
    );
    let cache = state.command_keymap();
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
        "{description} / キー割り当て: {count} 件{}",
        if conflict {
            " / キーの重なりがあります"
        } else {
            ""
        }
    );
    let response = table_row(ui, ("operation_family", id), &name, selected, false, cells);
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_description(description.clone())
    });
    let rect = response.rect;
    if conflict {
        let total: f32 = cells.iter().map(|c| c.weight).sum();
        let left = rect.left() + rect.width() * cells[0].weight / total;
        let right = left + rect.width() * cells[1].weight / total;
        let warning_rect = egui::Rect::from_min_max(
            egui::pos2(left + 2.0, rect.top() + 2.0),
            egui::pos2(right - 2.0, rect.bottom() - 2.0),
        );
        ui.painter().rect_stroke(
            warning_rect,
            2.0,
            egui::Stroke::new(1.0, ui.visuals().warn_fg_color),
            egui::StrokeKind::Inside,
        );
    }
    let center = egui::pos2(rect.left() + 7.0, rect.center().y);
    let points = if open {
        vec![
            center + egui::vec2(-4.0, -2.0),
            center + egui::vec2(4.0, -2.0),
            center + egui::vec2(0.0, 3.0),
        ]
    } else {
        vec![
            center + egui::vec2(-2.0, -4.0),
            center + egui::vec2(-2.0, 4.0),
            center + egui::vec2(3.0, 0.0),
        ]
    };
    ui.painter().add(egui::Shape::convex_polygon(
        points,
        ui.visuals().text_color(),
        egui::Stroke::NONE,
    ));
    if response.clicked() {
        if open {
            state.operation_view.open_families.remove(&id);
        } else {
            state.operation_view.open_families.insert(id);
        }
    }
}
pub(super) fn command_grouping(filters: &edit::Filters) -> bool {
    filters.command_filter.trim().is_empty()
        && filters.command_key_filter.trim().is_empty()
        && filters.command_assignment_filter != CommandAssignmentFilter::Assigned
        && filters.input_filter == 0
}
