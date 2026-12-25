//! Compare completed operations, without changing in-flight rules.
use super::*;
pub(super) const SETTLED_SIZE_EPSILON: f32 = 0.1;
pub(super) fn pointer_hit(
    snapshot: &probe::Snapshot,
    point: Option<egui::Pos2>,
) -> Option<probe::Widget> {
    let point = point?;
    snapshot
        .widgets
        .iter()
        .filter(|w| {
            w.clickable
                && w.interact.contains(point)
                && !matches!(
                    w.role,
                    accesskit::Role::GenericContainer
                        | accesskit::Role::Window
                        | accesskit::Role::Dialog
                )
        })
        .min_by(|a, b| a.interact.area().total_cmp(&b.interact.area()))
        .cloned()
}

pub(super) struct SettledSize {
    first_width: f32,
    before: egui::Vec2,
    last: egui::Vec2,
    identical: usize,
    quiet: usize,
    pending: Option<(u64, String, u64, bool, Option<&'static str>)>,
    frame: u64,
    parent: bool,
    previous_permitted: Option<(egui::Vec2, egui::Vec2)>,
    pointer_started: bool,
    pointer_only: bool,
    pointer_moved: bool,
    pointer_hit: Option<probe::Widget>,
    pointer_outside: bool,
}
impl SettledSize {
    pub(super) fn is_settled(&self) -> bool {
        self.pending.is_none() || self.identical >= 2
    }
    pub(super) fn new(rect: egui::Rect, parent: bool, frame: u64) -> Self {
        Self {
            first_width: rect.width(),
            before: rect.size(),
            last: rect.size(),
            identical: 2,
            quiet: 0,
            pending: None,
            frame,
            parent,
            previous_permitted: None,
            pointer_started: false,
            pointer_only: false,
            pointer_moved: false,
            pointer_hit: None,
            pointer_outside: false,
        }
    }
    pub(super) fn begin(
        &mut self,
        epoch: u64,
        operation: &str,
        input: bool,
        wheel: bool,
        phase_size: bool,
        allow_width: Option<&'static str>,
        case: &str,
        screen: &str,
        report: &mut probe::Report,
    ) {
        let changed = self.pending.as_ref().is_some_and(|p| p.0 != epoch);
        let burst = input && self.quiet >= 2 && self.identical >= 2;
        if changed || burst {
            self.finish(case, screen, report);
        }
        if self.pending.is_none() {
            let height = !self.parent && !wheel && (operation.starts_with("click") || phase_size);
            self.pending = Some((
                epoch,
                if burst {
                    format!("{operation} / input burst")
                } else {
                    operation.into()
                },
                self.frame + 1,
                height,
                if self.parent { None } else { allow_width },
            ));
            self.identical = 0;
            self.quiet = 0;
            self.pointer_started = false;
            self.pointer_only = false;
            self.pointer_moved = false;
            self.pointer_hit = None;
            self.pointer_outside = false;
        }
    }
    pub(super) fn pointer_input(
        &mut self,
        hit: Option<probe::Widget>,
        only_moves: bool,
        moved: bool,
    ) {
        if !self.pointer_started {
            self.pointer_started = true;
            self.pointer_hit = hit;
            self.pointer_only = only_moves;
        } else {
            self.pointer_only &= only_moves;
        }
        self.pointer_moved |= moved;
    }
    pub(super) fn pointer_after(&mut self, snapshot: &probe::Snapshot, point: Option<egui::Pos2>) {
        self.pointer_outside = self.pointer_hit.as_ref().is_some_and(|hit| {
            snapshot
                .widgets
                .iter()
                .chain(&snapshot.invisible)
                .find(|w| {
                    w.role == hit.role && w.text == hit.text && w.occurrence == hit.occurrence
                })
                .is_some_and(|w| point.is_none_or(|p| !w.interact.contains(p)))
        });
    }
    pub(super) fn observe(&mut self, rect: egui::Rect, frame: u64, input: bool) {
        if frame == self.frame {
            return;
        }
        self.identical = if self.last == rect.size() {
            self.identical + 1
        } else {
            1
        };
        self.last = rect.size();
        self.frame = frame;
        self.quiet = if input { 0 } else { self.quiet + 1 };
    }
    pub(super) fn finish(&mut self, case: &str, screen: &str, report: &mut probe::Report) {
        let Some((_, operation, start, height_unbounded, width_unbounded)) = self.pending.take()
        else {
            return;
        };
        if self.identical < 2 {
            self.previous_permitted = None;
            report.issue(
                case,
                screen,
                "settled-size",
                if self.parent {
                    "parent window did not settle"
                } else {
                    "window did not settle"
                },
                self.frame,
                &format!(
                    "{operation} / before=({:.6},{:.6}) after=({:.6},{:.6})",
                    self.before.x, self.before.y, self.last.x, self.last.y
                ),
            );
            self.before = self.last;
            return;
        }
        let delta = self.last - self.before;
        // Reuse only witnessed exceptions for this window and operation's frame range.
        let permitted = |axis: usize, known_only: bool| {
            !self.parent
                && report.findings.iter().any(|f| {
                    f.case == case
                        && f.screen == screen
                        && f.frame >= start
                        && f.frame <= self.frame
                        && f.kind == probe::FindingKind::Compare
                        && (f.component == "window" && f.delta[axis + 2].abs() > probe::EPSILON
                            || axis == 0
                                && f.rule == "3-window-x"
                                && f.component.starts_with("window ")
                                && f.delta[0].abs() > probe::EPSILON)
                        && known::KNOWN
                            .iter()
                            .chain(known::ALLOWED.iter().filter(|_| !known_only))
                            .any(|e| known::matches(e, f))
                })
        };
        let close = |a: egui::Vec2, b: egui::Vec2| {
            (a.x - b.x).abs() <= SETTLED_SIZE_EPSILON && (a.y - b.y).abs() <= SETTLED_SIZE_EPSILON
        };
        let return_shape = !self.parent
            && self.previous_permitted.is_some_and(|(before, after)| {
                close(self.before, after)
                    && close(self.last, before)
                    && before.y > after.y + SETTLED_SIZE_EPSILON
                    && delta.y > SETTLED_SIZE_EPSILON
            });
        let return_name = if return_shape
            && self.pointer_started
            && self.pointer_only
            && self.pointer_moved
            && self.pointer_outside
        {
            self.pointer_hit.as_ref().map(|w| w.name())
        } else {
            None
        };
        let known_change = delta.y.abs() > probe::EPSILON && permitted(1, true);
        let width_allowed = delta.x.abs() > SETTLED_SIZE_EPSILON && width_unbounded.is_some()
            || delta.x.abs() > probe::EPSILON
                && !operation.starts_with("phase")
                && permitted(0, false);
        // An inverse of a witnessed exception must still be reported for non-pointer input.
        let height_allowed = delta.y.abs() > probe::EPSILON
            && ((height_unbounded && !return_shape) || permitted(1, false));
        let detail = format!(
            "{operation} / before=({:.6},{:.6}) after=({:.6},{:.6})",
            self.before.x, self.before.y, self.last.x, self.last.y
        );
        if let Some(reason) = width_unbounded {
            if delta.x.abs() <= SETTLED_SIZE_EPSILON {
                report.issue(
                    case,
                    screen,
                    "settled-size",
                    "unused phase width declaration",
                    self.frame,
                    &format!("{detail} / reason={reason}"),
                );
            }
        }
        if width_allowed || height_allowed {
            eprintln!(
                "settled-size-preserved case={case} screen={screen} operation={operation:?} before=({:.6},{:.6}) after=({:.6},{:.6}) width={width_allowed} height={height_allowed}",
                self.before.x, self.before.y, self.last.x, self.last.y
            );
        }
        let scope = if self.parent {
            "parent window"
        } else {
            "window"
        };
        for (axis, change, allowed) in [
            ("width", delta.x, width_allowed),
            ("height", delta.y, height_allowed),
        ] {
            if !change.is_finite() || change.abs() > SETTLED_SIZE_EPSILON && !allowed {
                let mut d = [0.0; 4];
                d[if axis == "width" { 2 } else { 3 }] = change;
                report.findings.push(probe::Finding {
                    kind: probe::FindingKind::Compare,
                    case: case.into(),
                    screen: screen.into(),
                    rule: "settled-size".into(),
                    component: if axis == "height" {
                        return_name.as_ref().map_or_else(
                            || format!("{scope} {axis}"),
                            |name| format!("{scope} {axis} return from {name}"),
                        )
                    } else {
                        format!("{scope} {axis}")
                    },
                    delta: d,
                    frame: self.frame,
                    operation: detail.clone(),
                });
            }
        }
        if width_allowed {
            self.first_width += delta.x;
        }
        let accumulated = self.last.x - self.first_width;
        if !delta.x.is_finite()
            || !delta.y.is_finite()
            || delta.x.abs() > SETTLED_SIZE_EPSILON && !width_allowed
            || delta.y.abs() > SETTLED_SIZE_EPSILON && !height_allowed
            || !accumulated.is_finite()
            || accumulated.abs() > SETTLED_SIZE_EPSILON
        {
            eprintln!(
                "settled-size case={case} screen={screen} operation={operation:?} parent={} before=({:.6},{:.6}) after=({:.6},{:.6}) reference_width={:.6}",
                self.parent,
                self.before.x,
                self.before.y,
                self.last.x,
                self.last.y,
                self.first_width
            );
        }
        if !accumulated.is_finite() || accumulated.abs() > SETTLED_SIZE_EPSILON {
            report.findings.push(probe::Finding {
                kind: probe::FindingKind::Compare,
                case: case.into(),
                screen: screen.into(),
                rule: "settled-size".into(),
                component: format!("initial {scope} width"),
                delta: [0.0, 0.0, accumulated, 0.0],
                frame: self.frame,
                operation: format!("{detail} / reference_width={:.6}", self.first_width),
            });
        }
        self.previous_permitted = known_change.then_some((self.before, self.last));
        self.before = self.last;
    }
}
