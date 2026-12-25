//! Compare completed operations, without changing in-flight rules.
use super::*;
pub(super) const SETTLED_SIZE_EPSILON: f32 = 0.1;

pub(super) struct SettledSize {
    first_width: f32,
    before: egui::Vec2,
    last: egui::Vec2,
    identical: usize,
    quiet: usize,
    pending: Option<(u64, String, u64, bool, bool)>,
    frame: u64,
    parent: bool,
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
        }
    }
    pub(super) fn begin(
        &mut self,
        epoch: u64,
        operation: &str,
        input: bool,
        wheel: bool,
        phase_size: bool,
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
                !self.parent && !wheel && phase_size,
            ));
            self.identical = 0;
            self.quiet = 0;
        }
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
        let permitted = |axis: usize| {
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
                            .chain(known::ALLOWED)
                            .any(|e| known::matches(e, f))
                })
        };
        let width_allowed = delta.x.abs() > probe::EPSILON && (width_unbounded || permitted(0));
        let height_allowed = delta.y.abs() > probe::EPSILON && (height_unbounded || permitted(1));
        let detail = format!(
            "{operation} / before=({:.6},{:.6}) after=({:.6},{:.6})",
            self.before.x, self.before.y, self.last.x, self.last.y
        );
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
                    component: format!("{scope} {axis}"),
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
        self.before = self.last;
    }
}
