//! Explain a pressed control's movement from the same raw geometry as the probe.
use super::probe::{EPSILON, Snapshot, Widget};
use egui::accesskit;

#[derive(Clone, Copy, Debug)]
struct ScrollFacts {
    shift: egui::Vec2,
    old_height: f32,
    new_height: f32,
    old_visible: f32,
    new_visible: f32,
    was_at_end: bool,
    at_end: bool,
}

impl ScrollFacts {
    fn scroll_end(self, control_shift: egui::Vec2) -> bool {
        (control_shift.x - self.shift.x).abs() <= EPSILON
            && (control_shift.y - self.shift.y).abs() <= EPSILON
            && self.old_height - self.new_height > EPSILON
            && self.at_end
    }
}

fn all(snapshot: &Snapshot) -> impl Iterator<Item = &Widget> {
    snapshot.widgets.iter().chain(&snapshot.invisible)
}

fn same_part<'a>(snapshot: &'a Snapshot, previous: &Widget) -> Option<&'a Widget> {
    all(snapshot)
        .find(|w| w.id == previous.id && w.role == previous.role && w.text == previous.text)
        .or_else(|| {
            all(snapshot).find(|w| {
                w.role == previous.role
                    && w.text == previous.text
                    && w.occurrence == previous.occurrence
            })
        })
}

pub(super) fn explain(
    before: &Snapshot,
    after: &Snapshot,
    old: &Widget,
    now: &Widget,
) -> (bool, String) {
    let shift = now.rect.min - old.rect.min;
    // scroll_area.rs: content_ui is clipped by the viewport. Use only ancestors
    // of this control, never an unrelated scroll area's moving content.
    let candidates: Vec<_> = all(before)
        .filter(|body| {
            body.role == accesskit::Role::GenericContainer
                && old.ancestors.contains(&body.id)
                && body.rect.height() - body.interact.height() > EPSILON
                && body.interact.is_positive()
        })
        .filter_map(|body| {
            let next = all(after).find(|next| next.id == body.id)?;
            next.interact.is_positive().then_some(ScrollFacts {
                shift: next.rect.min - body.rect.min,
                old_height: body.rect.height(),
                new_height: next.rect.height(),
                old_visible: body.interact.height(),
                new_visible: next.interact.height(),
                was_at_end: (body.rect.bottom() - body.interact.bottom()).abs() <= EPSILON,
                at_end: (next.rect.bottom() - next.interact.bottom()).abs() <= EPSILON,
            })
        })
        .collect();
    // A clipped row is not the scrolling content root. Inspect the full extent,
    // rather than accepting whichever smaller ancestor happens to match.
    let facts = candidates
        .iter()
        .max_by(|a, b| a.old_height.total_cmp(&b.old_height));
    let scroll_end = facts.is_some_and(|facts| facts.scroll_end(shift));
    let mut changed = Vec::new();
    let named_part = |w: &Widget| {
        !matches!(
            w.role,
            accesskit::Role::GenericContainer | accesskit::Role::Window
        )
    };
    for previous in all(before).filter(|w| named_part(w) && w.rect.top() < old.rect.top()) {
        match same_part(after, previous) {
            Some(next) if (next.rect.height() - previous.rect.height()).abs() > EPSILON => changed
                .push(format!(
                    "{}:{:.2}->{:.2}",
                    previous.name(),
                    previous.rect.height(),
                    next.rect.height()
                )),
            None => changed.push(format!(
                "{}:{:.2}->absent",
                previous.name(),
                previous.rect.height()
            )),
            _ => {}
        }
    }
    for next in all(after).filter(|w| named_part(w) && w.rect.top() < now.rect.top()) {
        if same_part(before, next).is_none() {
            changed.push(format!("{}:absent->{:.2}", next.name(), next.rect.height()));
        }
    }
    let count = changed.len();
    changed.truncate(5);
    let content = facts.map_or_else(|| "content=none".into(), |facts| format!(
        "content_shift=({:.2},{:.2}) content_h={:.2}->{:.2} visible_h={:.2}->{:.2} end={}->{}",
        facts.shift.x, facts.shift.y, facts.old_height, facts.new_height,
        facts.old_visible, facts.new_visible, facts.was_at_end, facts.at_end));
    let explanation = format!(
        "class={} {} above_count={} above=[{}]",
        if scroll_end { "scroll-end" } else { "layout" },
        content,
        count,
        changed.join("; ")
    );
    (
        scroll_end,
        explanation.replace('\r', "\\r").replace('\n', "\\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> ScrollFacts {
        ScrollFacts {
            shift: egui::vec2(0.0, 21.0),
            old_height: 240.0,
            new_height: 219.0,
            old_visible: 160.0,
            new_visible: 160.0,
            was_at_end: true,
            at_end: true,
        }
    }

    fn position_report(facts: ScrollFacts, shift: egui::Vec2) -> super::super::probe::Report {
        let mut report = super::super::probe::Report::default();
        if !facts.scroll_end(shift) {
            let before = egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(40.0, 20.0));
            report.compare(
                "scroll_end",
                "fixture",
                "3",
                "Button:control#0",
                before,
                before.translate(shift),
                true,
                1,
                "click",
            );
        }
        report
    }

    #[test]
    fn dialog_stability_scroll_end_matching() {
        assert!(
            position_report(facts(), egui::vec2(0.0, 21.0))
                .findings
                .is_empty()
        );
    }
    #[test]
    fn dialog_stability_scroll_end_requires_shorter_content() {
        let mut facts = facts();
        facts.new_height = facts.old_height;
        assert!(
            !position_report(facts, egui::vec2(0.0, 21.0))
                .findings
                .is_empty()
        );
    }
    #[test]
    fn dialog_stability_scroll_end_requires_end() {
        let mut facts = facts();
        facts.at_end = false;
        assert!(
            !position_report(facts, egui::vec2(0.0, 21.0))
                .findings
                .is_empty()
        );
    }
    #[test]
    fn dialog_stability_scroll_end_requires_matching_shift() {
        assert!(
            !position_report(facts(), egui::vec2(0.0, 20.0))
                .findings
                .is_empty()
        );
    }
}
