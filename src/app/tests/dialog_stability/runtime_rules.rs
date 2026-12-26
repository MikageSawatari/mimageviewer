//! Shared checks used by every actual App pass.
use super::*;
pub(super) fn compare_sequence_frame(
    report: &mut probe::Report,
    case: &str,
    screen: &str,
    before: &probe::Snapshot,
    after: &probe::Snapshot,
    rule: &str,
    frame: u64,
    operation: &str,
) {
    if let (Some(a), Some(b)) = (before.rect, after.rect) {
        report.compare(case, screen, rule, "window", a, b, false, frame, operation);
    } else {
        report.issue(case, screen, rule, "window missing", frame, operation);
    }
    for text in ["  OK  ", "キャンセル"] {
        if let (Some(a), Some(b)) = (
            anchor_widget(before, accesskit::Role::Button, text),
            anchor_widget(after, accesskit::Role::Button, text),
        ) {
            report.compare(
                case, screen, rule, text, a.rect, b.rect, false, frame, operation,
            );
        } else {
            report.issue(case, screen, rule, text, frame, "missing sequence footer");
        }
    }
}
pub(super) fn click_state_changed(before: &str, after: Option<&str>) -> bool {
    after.is_some_and(|state| state != before)
}
pub(super) fn representative_row(
    case: &Case,
    widget: &probe::Widget,
    role: accesskit::Role,
    prefix: &str,
) -> bool {
    widget.role == role
        && widget.text.starts_with(prefix)
        && widget.enabled
        && case
            .choices
            .iter()
            .find(|choice| widget.matches(choice))
            .is_none_or(|choice| {
                matches!(
                    choice.action,
                    ChoiceAction::Click | ChoiceAction::ClickWitness(_)
                )
            })
}
pub(super) fn compare_window_x(
    report: &mut probe::Report,
    case: &str,
    screen: &str,
    before: egui::Rect,
    after: egui::Rect,
    frame: u64,
    operation: &str,
) {
    for (name, old, new) in [
        ("window left edge", before.left(), after.left()),
        ("window right edge", before.right(), after.right()),
    ] {
        let edge = |x| egui::Rect::from_min_max(egui::pos2(x, 0.0), egui::pos2(x, 0.0));
        report.compare(
            case,
            screen,
            "3-window-x",
            name,
            edge(old),
            edge(new),
            true,
            frame,
            operation,
        );
    }
}
impl RowFamily {
    pub(super) fn matches(&self, widget: &probe::Widget) -> bool {
        widget.role == self.role && widget.text.starts_with(self.prefix)
    }
}
pub(super) fn row_family_errors(families: &[RowFamily]) -> Vec<String> {
    families
        .iter()
        .filter(|family| family.prefix.trim().is_empty() || family.reason.trim().is_empty())
        .map(|_| "row family requires prefix and reason".into())
        .collect()
}
pub(super) fn report_row_families(
    case: &Case,
    seen: &HashSet<(usize, String)>,
    activated: &HashSet<String>,
    screen: &str,
    report: &mut probe::Report,
) {
    for (index, family) in case.row_families.iter().enumerate() {
        let mut names: Vec<_> = seen
            .iter()
            .filter(|(i, _)| *i == index)
            .map(|(_, name)| name)
            .collect();
        names.sort();
        let pressed = names
            .iter()
            .filter(|name| activated.contains(name.as_str()))
            .count();
        let omitted: Vec<_> = names
            .iter()
            .filter(|name| !activated.contains(name.as_str()))
            .collect();
        eprintln!(
            "omitted case={} screen={} kind=row-family total={} pressed={} omitted={} names={:?} prefix={:?} reason={}",
            case.name,
            screen,
            names.len(),
            pressed,
            omitted.len(),
            omitted,
            family.prefix,
            family.reason
        );
        if names.is_empty() && !family.may_be_absent {
            report.issue(
                case.name,
                screen,
                "choices",
                family.prefix,
                0,
                "row family never seen",
            );
        }
    }
}
pub(super) fn combo_display<'a>(case: &Case, name: &str, item: &'a str) -> &'a str {
    case.combo_displays
        .iter()
        .find(|(control, sample, _)| *control == name && *sample == item)
        .map_or(item, |(_, _, expected)| match expected {
            ComboExpected::Value(value) | ComboExpected::WithControl(value, _, _) => *value,
        })
}
pub(super) fn record_combo_sample(
    case: &Case,
    name: &str,
    item: &str,
    actual: Option<&str>,
    snapshot: &probe::Snapshot,
    samples: &mut HashSet<(String, String)>,
) -> Result<(), String> {
    let expected = combo_display(case, name, item);
    if actual != Some(expected) {
        return Err(format!(
            "combo selected wrong value {name}: sample={item:?} expected={expected:?} actual={actual:?}"
        ));
    }
    // Equal labels need the custom input present, or absent for the plain preset.
    for &(control, sample, expectation) in &case.combo_displays {
        if control != name {
            continue;
        }
        if let ComboExpected::WithControl(value, role, text) = expectation {
            if value != expected {
                continue;
            }
            let present = snapshot
                .widgets
                .iter()
                .chain(&snapshot.invisible)
                .any(|widget| widget.role == role && widget.text == text);
            if present != (sample == item) {
                return Err(format!(
                    "combo witness mismatch {name}: sample={item:?} {role:?}:{text} present={present}"
                ));
            }
        }
    }
    samples.insert((name.to_owned(), item.to_owned()));
    Ok(())
}
pub(super) fn combo_display_errors(case: &Case) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut errors: Vec<_> = case
        .combo_displays
        .iter()
        .filter_map(|&(name, item, display)| {
            let choice = case.choices.iter().find(|choice| choice.name() == name);
            let valid = choice.is_some_and(|choice| {
                choice.role == accesskit::Role::ComboBox
                    && match choice.action {
                        ChoiceAction::Combo(items) => items.contains(&item),
                        ChoiceAction::Skip(_) => true,
                        _ => false,
                    }
            });
            let empty = match display {
                ComboExpected::Value(value) => value.is_empty() || item == value,
                ComboExpected::WithControl(value, _, text) => value.is_empty() || text.is_empty(),
            };
            (!valid || empty || !seen.insert((name, item))).then(|| {
                format!("invalid combo display declaration {name}: {item:?} -> {display:?}")
            })
        })
        .collect();
    for choice in &case.choices {
        let ChoiceAction::Combo(items) = choice.action else {
            continue;
        };
        let name = choice.name();
        let mut displays = HashSet::new();
        for item in items {
            let expected = case
                .combo_displays
                .iter()
                .find(|(control, sample, _)| *control == name && sample == item)
                .map_or(ComboExpected::Value(*item), |(_, _, expected)| *expected);
            // A WithControl has the opposite presence requirement to Value.
            let key = match expected {
                ComboExpected::Value(value) => (value, false),
                ComboExpected::WithControl(value, _, _) => (value, true),
            };
            if !displays.insert(key) {
                errors.push(format!(
                    "overlapping combo display {name}: {item:?} -> {expected:?}"
                ));
            }
        }
    }
    errors
}
pub(super) fn set_frame_time(input: &mut egui::RawInput, frame: u64) {
    let time = Some(frame as f64 / 60.0);
    input.time = time;
    input.input_clock = time;
}
pub(super) fn phase_evidence(phase: &Phase, app: &App, snapshot: &probe::Snapshot) -> bool {
    phase.condition.map_or_else(
        || snapshot.marker(phase.marker),
        |condition| condition(app, snapshot),
    )
}
pub(super) fn phase_marker_changed(
    before: &probe::Snapshot,
    after: &probe::Snapshot,
    marker: &str,
) -> bool {
    !before.marker(marker) && after.marker(marker)
}
pub(super) fn anchor_widget<'a>(
    snapshot: &'a probe::Snapshot,
    role: accesskit::Role,
    text: &str,
) -> Option<&'a probe::Widget> {
    snapshot
        .widgets
        .iter()
        .find(|widget| widget.role == role && widget.text == text)
        .or_else(|| {
            // by_operation::draw appends key_status::description to the same logical row.
            snapshot.widgets.iter().find(|widget| {
                role == accesskit::Role::Button
                    && widget.role == role
                    && text.starts_with("操作を選ぶ: ")
                    && widget
                        .text
                        .strip_prefix(text)
                        .is_some_and(|suffix| suffix.starts_with(" / 重なり: "))
            })
        })
}
pub(super) fn audit_choices(
    case: &Case,
    snapshot: &probe::Snapshot,
    seen: &mut HashSet<String>,
    report: &mut probe::Report,
    screen: &str,
    frame: u64,
    operation: &str,
) {
    for widget in snapshot.widgets.iter().chain(&snapshot.invisible) {
        if widget.selection
            && !case.choices.iter().any(|choice| widget.matches(choice))
            && !case
                .row_families
                .iter()
                .any(|family| family.matches(widget))
            && seen.insert(widget.name())
        {
            report.issue(
                case.name,
                screen,
                "choices",
                &format!("unclassified {}", widget.name()),
                frame,
                operation,
            );
        }
    }
}
impl ChoiceCoverage {
    pub(super) fn validate_on_screen(
        &self,
        case: &str,
        screen: &str,
        choices: &[Choice],
        report: &mut probe::Report,
    ) {
        let start = report.findings.len();
        self.validate(case, choices, report);
        for finding in &mut report.findings[start..] {
            finding.screen = screen.into();
        }
        for choice in choices {
            if let ChoiceAction::Combo(items) = &choice.action {
                for item in *items {
                    if !self.samples.contains(&(choice.name(), item.to_string())) {
                        report.issue(
                            case,
                            screen,
                            "choices",
                            &choice.name(),
                            0,
                            &format!("combo sample never selected: {item}"),
                        );
                    }
                }
            }
        }
    }
}

pub(super) fn choice_reason_errors(choices: &[Choice]) -> Vec<String> {
    choices
        .iter()
        .filter_map(|choice| match &choice.action {
            ChoiceAction::Skip(reason) | ChoiceAction::NotShown(reason)
                if reason.trim().is_empty() =>
            {
                Some(format!("empty reason: {}", choice.name()))
            }
            _ => None,
        })
        .collect()
}

pub(super) fn position_owner_error(case: &Case, origins: &[(&str, &str)]) -> Option<String> {
    case.position_owner
        .filter(|owner| {
            !origins
                .iter()
                .any(|&(name, origin)| name == *owner && origin == case.origin)
        })
        .map(|owner| format!("unrelated position owner {owner}"))
}

#[test]
fn optional_operation_rows_have_a_required_owner_and_a_bounded_vocabulary() {
    let registered = super::cases();
    for case in &registered {
        for row in case.row_families.iter().filter(|r| r.may_be_absent) {
            let owner = if row.prefix == "追加先: " {
                "operation_customize_target_menu"
            } else if row.prefix == "相手から外す: " {
                "operation_customize_conflict"
            } else if [
                "一覧 / 右ドラッグ: ",
                "画像・ページ一覧 / 右ドラッグ: ",
                "動画・音声 / 右ドラッグ: ",
            ]
            .contains(&row.prefix)
            {
                "operation_customize_right_drag_choices"
            } else if row.prefix == "編集画面 / 右ドラッグ: " {
                "operation_customize_right_drag_edit_choices"
            } else if row.prefix == "画像 / 右ドラッグ: " {
                "operation_customize_right_drag_image_choices"
            } else {
                assert!(
                    crate::keymap::OPERATION_FAMILIES
                        .iter()
                        .any(|f| f.title == row.prefix),
                    "unexpected optional row {}",
                    row.prefix
                );
                "operation_customize_family_toggle"
            };
            assert!(
                registered.iter().any(|c| c.origin == owner
                    && c.row_families
                        .iter()
                        .any(|r| r.prefix == row.prefix && r.role == row.role && !r.may_be_absent)),
                "missing required owner for {}",
                row.prefix
            );
        }
    }
}

// Stage 2 is deliberately not dispatched by App yet. Exercise the same real
// frame entry without inventing an application switch just for the inventory.
#[test]
fn dialog_stability_operation_screen_modal_ownership() {
    crate::ui_dialogs::preferences::operation_customize::screen::assert_dialog_ownership();
}

#[test]
fn dialog_stability_operation_screen_layout_contract() {
    crate::ui_dialogs::preferences::operation_customize::screen::layout_contract();
}

#[test]
fn dialog_stability_operation_screen_input_contract() {
    crate::ui_dialogs::preferences::operation_customize::screen::stage3_contract();
}
