//! Shared checks used by every actual App pass.
use super::*;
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
