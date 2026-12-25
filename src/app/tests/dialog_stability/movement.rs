//! Explain a pressed control's movement from the same raw geometry as the probe.
use super::probe::{EPSILON, Snapshot, Widget, WidgetIndex};
use egui::accesskit;

#[derive(Clone, Copy, Debug)]
struct ScrollFacts {
    shift: egui::Vec2,
    old_height: f32,
    new_height: f32,
    old_visible: f32,
    new_visible: f32,
    old_interact: egui::Rect,
    new_interact: egui::Rect,
    was_at_end: bool,
    at_end: bool,
    old_offset: f32,
    new_offset: f32,
    new_bottom: f32,
    removed_bar_width: Option<f32>,
}

impl ScrollFacts {
    fn scroll_end(self, control_shift: egui::Vec2) -> bool {
        let shrink = self.old_height - self.new_height;
        let unchanged_viewport = self.old_height.is_finite()
            && self.new_height.is_finite()
            && self.shift.x.abs() <= EPSILON
            && control_shift.x.abs() <= EPSILON
            && self.shift.y > EPSILON
            && control_shift.y > EPSILON
            && self.shift.y <= shrink + EPSILON
            && control_shift.y <= shrink + EPSILON
            && [
                self.new_interact.left() - self.old_interact.left(),
                self.new_interact.top() - self.old_interact.top(),
                self.new_interact.width() - self.old_interact.width(),
                self.new_interact.height() - self.old_interact.height(),
            ]
            .iter()
            .all(|delta| delta.is_finite() && delta.abs() <= EPSILON)
            && (control_shift.x - self.shift.x).abs() <= EPSILON
            && (control_shift.y - self.shift.y).abs() <= EPSILON
            && self.old_height - self.new_height > EPSILON
            && self.at_end;
        unchanged_viewport || self.fits_after_shrink(control_shift)
    }
    fn fits_after_shrink(self, control: egui::Vec2) -> bool {
        let right = self.new_interact.right() - self.old_interact.right();
        self.old_height.is_finite()
            && self.new_height.is_finite()
            && self.old_height - self.new_height > EPSILON
            && self.new_height <= self.old_visible
            && self.new_offset.abs() <= EPSILON
            && self.old_offset > EPSILON
            && self.shift.x.abs() <= EPSILON
            && control.x.abs() <= EPSILON
            && (self.shift.y - self.old_offset).abs() <= EPSILON
            && (control.y - self.old_offset).abs() <= EPSILON
            && (self.new_interact.left() - self.old_interact.left()).abs() <= EPSILON
            && (self.new_interact.top() - self.old_interact.top()).abs() <= EPSILON
            && self.new_interact.bottom() <= self.old_interact.bottom() + EPSILON
            && (self.new_interact.bottom() >= self.old_interact.bottom() - EPSILON
                || (self.new_interact.bottom() - self.new_bottom).abs() <= EPSILON)
            && right >= -EPSILON
            && (right <= EPSILON
                || self
                    .removed_bar_width
                    .is_some_and(|width| right <= width + EPSILON))
    }
}

fn removed_bar_width(before: &Snapshot, after: &Snapshot, body: &Widget) -> Option<f32> {
    // scroll_area::Prepared::end creates the bar in the content Ui's caller.
    let caller = body.ancestors.iter().skip(1).find_map(|id| {
        all(before).find(|w| {
            w.id == *id
                && w.rect.height() < body.rect.height() - EPSILON
                && w.rect.contains_rect(body.interact)
        })
    })?;
    let bar = all(before).find(|bar| {
        bar.role == accesskit::Role::ScrollBar
            && bar.layer == body.layer
            && bar.rect.height() > bar.rect.width()
            && (bar.rect.top() - body.interact.top()).abs() <= EPSILON
            && (bar.rect.bottom() - body.interact.bottom()).abs() <= EPSILON
            && bar.rect.left() >= body.interact.right() - EPSILON
            && bar.ancestors.get(1) == Some(&caller.id)
    })?;
    let owner = *bar.ancestors.get(1)?;
    // Reject a retained bar, including a replacement id in the same caller.
    if all(after).any(|w| {
        w.role == accesskit::Role::ScrollBar
            && (w.id == bar.id
                || w.ancestors.get(1) == Some(&owner) && w.rect.height() > w.rect.width())
    }) {
        return None;
    }
    let old_owner = all(before).find(|w| w.id == owner)?;
    let new_owner = all(after).find(|w| w.id == owner)?;
    if (old_owner.rect.right() - new_owner.rect.right()).abs() > EPSILON
        || old_owner.rect.right() < bar.rect.right() - EPSILON
    {
        return None;
    }
    // The actual reserved gutter includes both margins, not just the painted track.
    let slot = old_owner.rect.right() - body.interact.right();
    (slot.is_finite() && slot > 0.0).then_some(slot)
}

fn all(snapshot: &Snapshot) -> impl Iterator<Item = &Widget> {
    snapshot.widgets.iter().chain(&snapshot.invisible)
}

fn record_change(changed: &mut Vec<String>, count: &mut usize, text: impl FnOnce() -> String) {
    *count += 1;
    if changed.len() < 5 {
        changed.push(text());
    }
}

pub(super) fn explain(
    before: &Snapshot,
    after: &Snapshot,
    old: &Widget,
    now: &Widget,
) -> (bool, String) {
    let shift = now.rect.min - old.rect.min;
    let before_index = WidgetIndex::new(all(before));
    let after_index = WidgetIndex::new(all(after));
    let ancestors: std::collections::HashSet<_> = old.ancestors.iter().copied().collect();
    // scroll_area.rs: content_ui is clipped by the viewport. Use only ancestors
    // of this control, never an unrelated scroll area's moving content.
    let candidates: Vec<_> = all(before)
        .filter(|body| {
            body.role == accesskit::Role::GenericContainer
                && ancestors.contains(&body.id)
                && body.rect.height() - body.interact.height() > EPSILON
                && body.interact.is_positive()
        })
        .filter_map(|body| {
            let next = *after_index.with_id(body.id).first()?;
            next.interact.is_positive().then_some(ScrollFacts {
                shift: next.rect.min - body.rect.min,
                old_height: body.rect.height(),
                new_height: next.rect.height(),
                old_visible: body.interact.height(),
                new_visible: next.interact.height(),
                old_interact: body.interact,
                new_interact: next.interact,
                was_at_end: (body.rect.bottom() - body.interact.bottom()).abs() <= EPSILON,
                at_end: (next.rect.bottom() - next.interact.bottom()).abs() <= EPSILON,
                old_offset: body.interact.top() - body.rect.top(),
                new_offset: next.interact.top() - next.rect.top(),
                new_bottom: next.rect.bottom(),
                removed_bar_width: removed_bar_width(before, after, body),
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
    let mut count = 0;
    let named_part = |w: &Widget| {
        !matches!(
            w.role,
            accesskit::Role::GenericContainer | accesskit::Role::Window
        )
    };
    for previous in all(before).filter(|w| named_part(w) && w.rect.top() < old.rect.top()) {
        match after_index.same_part(previous) {
            Some(next) if (next.rect.height() - previous.rect.height()).abs() > EPSILON => {
                record_change(&mut changed, &mut count, || {
                    format!(
                        "{}:{:.2}->{:.2}",
                        previous.name(),
                        previous.rect.height(),
                        next.rect.height()
                    )
                })
            }
            None => record_change(&mut changed, &mut count, || {
                format!("{}:{:.2}->absent", previous.name(), previous.rect.height())
            }),
            _ => {}
        }
    }
    for next in all(after).filter(|w| named_part(w) && w.rect.top() < now.rect.top()) {
        if before_index.same_part(next).is_none() {
            record_change(&mut changed, &mut count, || {
                format!("{}:absent->{:.2}", next.name(), next.rect.height())
            });
        }
    }
    let content = facts.map_or_else(|| "content=none".into(), |facts| format!(
        "content_shift=({:.2},{:.2}) content_h={:.2}->{:.2} visible_h={:.2}->{:.2} end={}->{} viewport={:?}->{:?} offset={:.2}->{:.2} removed_bar_width={:?}",
        facts.shift.x, facts.shift.y, facts.old_height, facts.new_height,
        facts.old_visible, facts.new_visible, facts.was_at_end, facts.at_end,
        facts.old_interact, facts.new_interact, facts.old_offset, facts.new_offset, facts.removed_bar_width));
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

    #[test]
    fn dialog_stability_movement_counts_all_changes_but_formats_first_five() {
        let mut changed = Vec::new();
        let mut count = 0;
        let formatted = std::cell::Cell::new(0);
        for i in 0..8 {
            record_change(&mut changed, &mut count, || {
                formatted.set(formatted.get() + 1);
                format!("row {i}")
            });
        }
        assert_eq!(count, 8);
        assert_eq!(formatted.get(), 5);
        assert_eq!(changed, ["row 0", "row 1", "row 2", "row 3", "row 4"]);
    }

    fn facts() -> ScrollFacts {
        ScrollFacts {
            shift: egui::vec2(0.0, 21.0),
            old_height: 240.0,
            new_height: 219.0,
            old_visible: 160.0,
            new_visible: 160.0,
            old_interact: egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 160.0)),
            new_interact: egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 160.0)),
            was_at_end: true,
            at_end: true,
            old_offset: 21.0,
            new_offset: 0.0,
            new_bottom: 219.0,
            removed_bar_width: None,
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
        let mut horizontal = facts();
        horizontal.shift.x = 30.0;
        assert!(
            !position_report(horizontal, egui::vec2(30.0, 21.0))
                .findings
                .is_empty()
        );
        let mut backward = facts();
        backward.shift.y = -21.0;
        assert!(
            !position_report(backward, egui::vec2(0.0, -21.0))
                .findings
                .is_empty()
        );
        let mut overshoot = facts();
        overshoot.shift.y = 22.0;
        assert!(
            !position_report(overshoot, egui::vec2(0.0, 22.0))
                .findings
                .is_empty()
        );
        for change in [egui::vec2(1.0, 0.0), egui::vec2(0.0, 1.0)] {
            let mut moved_viewport = facts();
            moved_viewport.new_interact = moved_viewport.new_interact.translate(change);
            assert!(
                !position_report(moved_viewport, egui::vec2(0.0, 21.0))
                    .findings
                    .is_empty()
            );
        }
        let mut resized_viewport = facts();
        resized_viewport.new_interact.max.y += 1.0;
        assert!(
            !position_report(resized_viewport, egui::vec2(0.0, 21.0))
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
