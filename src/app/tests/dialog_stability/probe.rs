//! Last-pass geometry and the common, baseline-relative rules.
use super::*;
use std::collections::{HashMap, HashSet};

// Ephemeral indexes: Snapshot vectors can be edited by scroll filtering and
// fixtures, so no cached index may outlive an immutable comparison.
pub(super) struct WidgetIndex<'a> {
    identity: HashMap<(egui::Id, accesskit::Role, &'a str), &'a Widget>,
    name: HashMap<(accesskit::Role, &'a str, usize), &'a Widget>,
    id_role: HashMap<(egui::Id, accesskit::Role), &'a Widget>,
    by_id: HashMap<egui::Id, Vec<&'a Widget>>,
}
impl<'a> WidgetIndex<'a> {
    pub fn new(widgets: impl Iterator<Item = &'a Widget>) -> Self {
        let mut result = Self {
            identity: HashMap::new(),
            name: HashMap::new(),
            id_role: HashMap::new(),
            by_id: HashMap::new(),
        };
        for widget in widgets {
            result
                .identity
                .entry((widget.id, widget.role, widget.text.as_str()))
                .or_insert(widget);
            result
                .name
                .entry((widget.role, widget.text.as_str(), widget.occurrence))
                .or_insert(widget);
            result
                .id_role
                .entry((widget.id, widget.role))
                .or_insert(widget);
            result.by_id.entry(widget.id).or_default().push(widget);
        }
        result
    }
    pub fn same_part(&self, previous: &Widget) -> Option<&'a Widget> {
        self.identity
            .get(&(previous.id, previous.role, previous.text.as_str()))
            .copied()
            .or_else(|| {
                self.name
                    .get(&(previous.role, previous.text.as_str(), previous.occurrence))
                    .copied()
            })
    }
    pub fn with_id(&self, id: egui::Id) -> &[&'a Widget] {
        self.by_id.get(&id).map_or(&[], Vec::as_slice)
    }
}

struct SnapshotLookup<'a> {
    visible: WidgetIndex<'a>,
    names: HashSet<(accesskit::Role, &'a str)>,
}
impl<'a> SnapshotLookup<'a> {
    fn new(snapshot: &'a Snapshot) -> Self {
        Self {
            visible: WidgetIndex::new(snapshot.widgets.iter()),
            names: snapshot
                .widgets
                .iter()
                .chain(&snapshot.invisible)
                .map(|w| (w.role, w.text.as_str()))
                .collect(),
        }
    }
    fn find(&self, previous: &Widget) -> Option<&'a Widget> {
        self.visible.same_part(previous).or_else(|| {
            if self
                .names
                .contains(&(previous.role, previous.text.as_str()))
            {
                None
            } else {
                self.visible
                    .id_role
                    .get(&(previous.id, previous.role))
                    .copied()
            }
        })
    }
}

pub(super) const EPSILON: f32 = 0.5;

fn rect_delta(before: egui::Rect, after: egui::Rect) -> [f32; 4] {
    [
        after.left() - before.left(),
        after.top() - before.top(),
        after.width() - before.width(),
        after.height() - before.height(),
    ]
}
fn exceeds(delta: &[f32; 4], position_only: bool) -> bool {
    delta[..if position_only { 2 } else { 4 }]
        .iter()
        .any(|d| !d.is_finite() || d.abs() > EPSILON)
}

#[derive(Clone, Debug)]
pub(super) struct Widget {
    pub id: egui::Id,
    pub layer: egui::LayerId,
    pub rect: egui::Rect,
    pub interact: egui::Rect,
    pub enabled: bool,
    pub clickable: bool,
    pub role: accesskit::Role,
    pub text: String,
    pub value: String,
    pub occurrence: usize,
    pub state: String,
    pub selection: bool,
    pub selected: bool,
    /// Raw widget/Ui ancestry, including self, from nearest to outermost.
    pub ancestors: Vec<egui::Id>,
    pub clipped: bool,
}

impl Widget {
    pub fn name(&self) -> String {
        format!("{:?}:{}#{}", self.role, self.text, self.occurrence)
    }
    pub fn matches(&self, choice: &Choice) -> bool {
        self.role == choice.role && self.text == choice.text && self.occurrence == choice.occurrence
    }
}

#[derive(Clone, Debug)]
pub(super) struct Snapshot {
    pub rect: Option<egui::Rect>,
    pub widgets: Vec<Widget>,
    /// Clipped widgets retain their names for choice auditing, but are not measured.
    pub invisible: Vec<Widget>,
    pub hidden: usize,
}

impl Snapshot {
    pub fn restore_widget_info(&mut self, ctx: &egui::Context) {
        for widget in self.widgets.iter_mut().chain(&mut self.invisible) {
            if widget.role == accesskit::Role::GenericContainer {
                if let Some(info) = ctx.viewport(|v| v.prev_pass.widgets.info(widget.id).cloned()) {
                    widget.role = info.role;
                    widget.text = info.label.unwrap_or_default();
                }
            }
        }
    }
    pub fn capture(ctx: &egui::Context, output: &egui::FullOutput, area: egui::Id) -> Self {
        let layer = ctx
            .viewport(|v| {
                // widget_rect.rs:168 retains empty layer keys. A Window's
                // phase can change order while keeping the same Area id.
                v.prev_pass
                    .widgets
                    .layer_ids()
                    .filter(|l| l.id == area)
                    .max_by_key(|l| v.prev_pass.widgets.get_layer(*l).count())
            })
            .unwrap_or_else(|| egui::LayerId::new(egui::Order::Middle, area));
        Self::capture_layer(ctx, output, layer)
    }

    pub fn capture_layer(
        ctx: &egui::Context,
        output: &egui::FullOutput,
        layer: egui::LayerId,
    ) -> Self {
        let nodes: HashMap<_, _> = output
            .platform_output
            .accesskit_update
            .as_ref()
            .map(|update| update.nodes.iter().map(|(id, node)| (*id, node)).collect())
            .unwrap_or_default();
        let rects = ctx.viewport(|v| {
            v.prev_pass
                .widgets
                .get_layer(layer)
                .copied()
                .collect::<Vec<_>>()
        });
        let parents: HashMap<_, _> = rects.iter().map(|raw| (raw.id, raw.parent_id)).collect();
        let mut widgets = Vec::new();
        let mut invisible = Vec::new();
        let mut hidden = 0;
        let mut occurrences = HashMap::new();
        let transform = ctx.layer_transform_to_global(layer);
        let area_rect = ctx
            .memory(|m| m.area_rect(layer.id))
            .map(|r| transform.map_or(r, |t| t * r));
        let content_rect = ctx.content_rect();
        let content_rect = transform.map_or(content_rect, |t| t * content_rect);
        for raw in rects {
            let raw = transform.map_or(raw, |t| raw.transform(t));
            // Modal's screen-sized backdrop shares the body's layer.
            if area_rect.is_some_and(|r| !r.contains_rect(raw.rect)) && raw.rect == content_rect {
                continue;
            }
            // Ui::is_visible excludes sizing passes. Clipping does not: AccessKit
            // still exports those nodes, so assign their occurrences before filtering.
            if !raw.visible {
                hidden += 1;
                continue;
            }
            let node = nodes.get(&raw.id.accesskit_id());
            let role = node.map_or(accesskit::Role::GenericContainer, |n| n.role());
            let text = node
                .map(|n| {
                    if n.role() != accesskit::Role::ComboBox {
                        if let Some(label) = n.label() {
                            return label.to_owned();
                        }
                    }
                    let mut labels = Vec::new();
                    let mut stack = n.labelled_by().to_vec();
                    let mut seen = HashSet::new();
                    while let Some(id) = stack.pop() {
                        if !seen.insert(id) {
                            continue;
                        }
                        if let Some(target) = nodes.get(&id) {
                            if let Some(label) = target.label().or(target.value()) {
                                labels.push(label);
                            } else {
                                stack.extend(target.labelled_by());
                            }
                        }
                    }
                    if labels.is_empty() {
                        if n.role() == accesskit::Role::ComboBox {
                            n.label()
                                .filter(|label| Some(*label) != n.value())
                                .unwrap_or("(unnamed ComboBox)")
                                .to_owned()
                        } else {
                            n.value().unwrap_or("").to_owned()
                        }
                    } else {
                        labels.reverse();
                        labels.join(" ")
                    }
                })
                .unwrap_or_default();
            let state = node
                .map(|n| {
                    format!(
                        "{:?}/{:?}/{:?}/{:?}/{}",
                        n.toggled(),
                        n.is_selected(),
                        n.is_expanded(),
                        n.value(),
                        text
                    )
                })
                .unwrap_or_default();
            let selection = node.is_some_and(|n| {
                n.toggled().is_some() || n.is_selected().is_some() || n.is_expanded().is_some()
            }) || matches!(
                role,
                accesskit::Role::CheckBox
                    | accesskit::Role::RadioButton
                    | accesskit::Role::ComboBox
                    | accesskit::Role::DisclosureTriangle
                    | accesskit::Role::Switch
                    | accesskit::Role::Tab
            );
            let occurrence = occurrences.entry((role, text.clone())).or_insert(0);
            let widget = Widget {
                id: raw.id,
                layer,
                rect: raw.rect,
                interact: raw.interact_rect,
                enabled: raw.enabled,
                clickable: raw.sense.senses_click(),
                role,
                text,
                value: node.and_then(|n| n.value()).unwrap_or("").to_owned(),
                occurrence: *occurrence,
                state,
                selection,
                selected: matches!(
                    role,
                    accesskit::Role::RadioButton | accesskit::Role::Button | accesskit::Role::Tab
                ) && node.is_some_and(|n| {
                    n.is_selected() == Some(true) || n.toggled() == Some(accesskit::Toggled::True)
                }),
                ancestors: {
                    let mut ancestors = Vec::new();
                    let mut seen = HashSet::new();
                    let mut id = raw.id;
                    while seen.insert(id) {
                        ancestors.push(id);
                        match parents.get(&id) {
                            Some(parent) => id = *parent,
                            None => break,
                        }
                    }
                    ancestors
                },
                clipped: raw.rect.left() < raw.interact_rect.left() - EPSILON
                    || raw.rect.top() < raw.interact_rect.top() - EPSILON
                    || raw.rect.right() > raw.interact_rect.right() + EPSILON
                    || raw.rect.bottom() > raw.interact_rect.bottom() + EPSILON,
            };
            *occurrence += 1;
            if raw.interact_rect.is_positive() {
                widgets.push(widget);
            } else {
                hidden += 1;
                invisible.push(widget);
            }
        }
        Self {
            rect: area_rect,
            widgets,
            invisible,
            hidden,
        }
    }

    pub fn marker(&self, marker: &str) -> bool {
        self.widgets.iter().any(|w| w.text.contains(marker))
    }
    pub fn find(&self, previous: &Widget) -> Option<&Widget> {
        self.widgets
            .iter()
            .find(|w| w.id == previous.id && w.role == previous.role && w.text == previous.text)
            .or_else(|| {
                self.widgets.iter().find(|w| {
                    w.role == previous.role
                        && w.text == previous.text
                        && w.occurrence == previous.occurrence
                })
            })
            .or_else(|| {
                // A positional id can be reused by a sibling. Only permit a
                // changed name when the original name is absent even offscreen.
                if self
                    .widgets
                    .iter()
                    .chain(&self.invisible)
                    .any(|w| w.role == previous.role && w.text == previous.text)
                {
                    return None;
                }
                self.widgets
                    .iter()
                    .find(|w| w.id == previous.id && w.role == previous.role)
            })
    }

    pub fn find_any(&self, previous: &Widget) -> Option<&Widget> {
        self.find(previous)
            .or_else(|| {
                self.invisible.iter().find(|w| {
                    w.id == previous.id && w.role == previous.role && w.text == previous.text
                })
            })
            .or_else(|| {
                self.invisible.iter().find(|w| {
                    w.role == previous.role
                        && w.text == previous.text
                        && w.occurrence == previous.occurrence
                })
            })
    }

    fn clipped_containers(&self) -> impl Iterator<Item = &Widget> {
        let parents: HashSet<_> = self
            .widgets
            .iter()
            .chain(&self.invisible)
            .flat_map(|child| {
                child
                    .ancestors
                    .iter()
                    .copied()
                    .filter(move |id| *id != child.id)
            })
            .collect();
        self.widgets
            .iter()
            .chain(&self.invisible)
            .filter(move |container| {
                container.clipped
                    && container.role == accesskit::Role::GenericContainer
                    && parents.contains(&container.id)
            })
    }

    /// Observed content positions, independent of scroll implementation/state.
    pub fn scroll_bodies(&self) -> Vec<Widget> {
        self.clipped_containers()
            .filter(|body| {
                body.interact.is_positive() && body.rect.height() - body.interact.height() > EPSILON
            })
            .cloned()
            .collect()
    }

    /// Relative positions include the clipped content of virtualized lists.
    pub fn position_key(&self) -> Vec<(egui::Id, egui::Vec2)> {
        let origin = self.rect.map_or(egui::Pos2::ZERO, |rect| rect.min);
        let mut key: Vec<_> = self
            .clipped_containers()
            .map(|container| (container.id, container.rect.min - origin))
            .collect();
        key.sort_by_key(|(id, _)| id.value());
        key
    }

    /// Only moving, clipped entries on the requested widget's raw chain
    /// may be excluded from exterior comparisons.
    pub fn moving_roots(&self, after: &Self, target: &Widget) -> Vec<egui::Id> {
        let after_index = WidgetIndex::new(after.widgets.iter().chain(&after.invisible));
        self.widgets
            .iter()
            .chain(&self.invisible)
            .filter(|container| target.ancestors.contains(&container.id))
            .filter(|container| {
                after_index.with_id(container.id).iter().any(|now| {
                    (container.clipped || now.clipped)
                        && ((now.rect.min.x - container.rect.min.x).abs() > EPSILON
                            || (now.rect.min.y - container.rect.min.y).abs() > EPSILON)
                })
            })
            .map(|container| container.id)
            .collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum FindingKind {
    Issue,
    Compare,
}

#[derive(Clone, Debug)]
pub(super) struct Finding {
    pub kind: FindingKind,
    pub case: String,
    pub screen: String,
    pub rule: String,
    pub component: String,
    pub delta: [f32; 4],
    pub frame: u64,
    pub operation: String,
}

#[derive(Default)]
pub(super) struct Report {
    pub findings: Vec<Finding>,
}

pub(super) struct Summary {
    pub first: Finding,
    pub peak: [f32; 4],
    pub frames: usize,
    order: usize,
}

impl Report {
    pub fn opening(
        &mut self,
        case: &str,
        screen: &str,
        before: &Snapshot,
        after: &Snapshot,
        frame: u64,
        operation: &str,
    ) {
        match (before.rect, after.rect) {
            (Some(a), Some(b)) => self.compare(
                case, screen, "opening", "window", a, b, false, frame, operation,
            ),
            _ => self.issue(case, screen, "opening", "missing window", frame, operation),
        }
    }

    pub fn settled(
        &self,
        case: &str,
        screen: &str,
        operation: &str,
        before: &Widget,
        after: &Widget,
        old_window: Option<egui::Rect>,
        new_window: Option<egui::Rect>,
        explanation: &str,
    ) {
        let a = before.rect;
        let b = after.rect;
        let delta = [
            b.left() - a.left(),
            b.top() - a.top(),
            b.width() - a.width(),
            b.height() - a.height(),
        ];
        let window_moved = old_window.zip(new_window).is_some_and(|(a, b)| {
            [
                a.left() - b.left(),
                a.top() - b.top(),
                a.width() - b.width(),
                a.height() - b.height(),
            ]
            .iter()
            .any(|d| d.abs() > EPSILON)
        });
        if delta.iter().any(|d| d.abs() > EPSILON) || window_moved {
            let value = |w: &Widget| {
                if w.value.is_empty() {
                    w.state.clone()
                } else {
                    w.value.clone()
                }
            };
            let clean = |s: String| s.replace('|', "\\|").replace('\n', "<br>");
            eprintln!(
                "settled: case | screen | component | operation | before | after | dx | dy | dw | window before | window after | movement\n--- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | ---\n{} | {} | {} | {} | {} | {} | {:+.2} | {:+.2} | {:+.2} | {:?} | {:?} | {}",
                case,
                screen,
                clean(before.name()),
                clean(operation.into()),
                clean(value(before)),
                clean(value(after)),
                delta[0],
                delta[1],
                delta[2],
                old_window,
                new_window,
                clean(explanation.into())
            );
        }
    }
    pub fn issue(
        &mut self,
        case: &str,
        screen: &str,
        rule: &str,
        component: &str,
        frame: u64,
        operation: &str,
    ) {
        self.findings.push(Finding {
            kind: FindingKind::Issue,
            case: case.into(),
            screen: screen.into(),
            rule: rule.into(),
            component: component.into(),
            delta: [0.0; 4],
            frame,
            operation: operation.into(),
        });
    }

    pub fn compare(
        &mut self,
        case: &str,
        screen: &str,
        rule: &str,
        component: &str,
        baseline: egui::Rect,
        current: egui::Rect,
        position_only: bool,
        frame: u64,
        operation: &str,
    ) {
        let delta = rect_delta(baseline, current);
        if exceeds(&delta, position_only) {
            self.findings.push(Finding {
                kind: FindingKind::Compare,
                case: case.into(),
                screen: screen.into(),
                rule: rule.into(),
                component: component.into(),
                delta,
                frame,
                operation: operation.into(),
            });
        }
    }

    pub fn stable(
        &mut self,
        case: &str,
        screen: &str,
        rule: &str,
        baseline: &Snapshot,
        current: &Snapshot,
        frame: u64,
        operation: &str,
    ) {
        match (baseline.rect, current.rect) {
            (Some(a), Some(b)) => {
                self.compare(case, screen, rule, "window", a, b, false, frame, operation)
            }
            _ => self.issue(case, screen, rule, "missing window", frame, operation),
        }
        let current_index = SnapshotLookup::new(current);
        let baseline_index = SnapshotLookup::new(baseline);
        for widget in &baseline.widgets {
            if let Some(now) = current_index.find(widget) {
                // Stable frames need no component-name allocation. The exact
                // compare predicate also preserves nonfinite-geometry failures.
                if !exceeds(&rect_delta(widget.rect, now.rect), false) {
                    continue;
                }
                self.compare(
                    case,
                    screen,
                    rule,
                    &widget.name(),
                    widget.rect,
                    now.rect,
                    false,
                    frame,
                    operation,
                );
            } else {
                self.issue(
                    case,
                    screen,
                    rule,
                    &format!("missing {}", widget.name()),
                    frame,
                    operation,
                );
            }
        }
        for widget in &current.widgets {
            if baseline_index.find(widget).is_none() {
                self.issue(
                    case,
                    screen,
                    rule,
                    &format!("added {}", widget.name()),
                    frame,
                    operation,
                );
            }
        }
    }

    pub fn summaries(&self) -> Vec<Summary> {
        let mut groups = std::collections::BTreeMap::new();
        for (order, f) in self.findings.iter().enumerate() {
            let key = (
                f.case.clone(),
                f.screen.clone(),
                f.rule.clone(),
                f.component != "window",
                f.component.clone(),
                f.kind,
            );
            let (summary, frames) = groups.entry(key).or_insert_with(|| {
                (
                    Summary {
                        first: f.clone(),
                        peak: f.delta,
                        frames: 0,
                        order,
                    },
                    std::collections::BTreeSet::new(),
                )
            });
            if f.frame < summary.first.frame {
                summary.first = f.clone();
                summary.order = order;
            }
            for (peak, value) in summary.peak.iter_mut().zip(f.delta) {
                if value.abs() > peak.abs() || !value.is_finite() {
                    *peak = value;
                }
            }
            frames.insert(f.frame);
            summary.frames = frames.len();
        }
        let mut summaries: Vec<_> = groups.into_values().map(|(summary, _)| summary).collect();
        summaries.sort_by(|a, b| {
            (
                &a.first.case,
                &a.first.screen,
                &a.first.rule,
                a.first.component != "window",
                a.first.frame,
                a.order,
            )
                .cmp(&(
                    &b.first.case,
                    &b.first.screen,
                    &b.first.rule,
                    b.first.component != "window",
                    b.first.frame,
                    b.order,
                ))
        });
        summaries
    }

    pub fn table(&self) -> String {
        fn cell(text: &str) -> String {
            text.replace('|', "\\|")
                .replace('\r', "")
                .replace('\n', "<br>")
        }
        let mut text = String::from(
            "case | screen | rule | component | peak (dx, dy, dw, dh) | first frame | previous operation | affected frames | kind\n--- | --- | --- | --- | --- | --- | --- | --- | ---\n",
        );
        let summaries = self.summaries();
        let mut groups = std::collections::BTreeMap::new();
        for summary in &summaries {
            let f = &summary.first;
            groups
                .entry((&f.case, &f.screen, &f.rule))
                .or_insert_with(Vec::new)
                .push(summary);
        }
        for ((case, screen, rule), rows) in groups {
            let mut shown = 0;
            let mut omitted = 0;
            for summary in rows {
                let f = &summary.first;
                if f.component != "window" {
                    if shown >= 5 && rule != "choices" && rule != "ready" {
                        omitted += 1;
                        continue;
                    }
                    shown += 1;
                }
                text.push_str(&format!(
                    "{} | {} | {} | {} | {:?} | {} | {} | {} | {:?}\n",
                    cell(&f.case),
                    cell(&f.screen),
                    cell(&f.rule),
                    cell(&f.component),
                    summary.peak,
                    f.frame,
                    cell(&f.operation),
                    summary.frames,
                    f.kind
                ));
            }
            if omitted != 0 {
                text.push_str(&format!(
                    "{} | {} | {} | ほか {omitted} 個 | — | — | — | — | —\n",
                    cell(case),
                    cell(screen),
                    cell(rule)
                ));
            }
        }
        text
    }
}

#[cfg(test)]
mod indexed_tests {
    use super::*;
    fn widget(id: u64, text: &str, occurrence: usize) -> Widget {
        Widget {
            id: egui::Id::unique(id),
            layer: egui::LayerId::background(),
            rect: egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(20.0, 20.0)),
            interact: egui::Rect::NOTHING,
            enabled: true,
            clickable: true,
            role: accesskit::Role::Button,
            text: text.into(),
            value: String::new(),
            occurrence,
            state: String::new(),
            selection: false,
            selected: false,
            ancestors: Vec::new(),
            clipped: false,
        }
    }
    #[test]
    fn dialog_stability_index_preserves_find_priority_and_first_match() {
        let snapshot = Snapshot {
            rect: None,
            widgets: vec![
                widget(1, "replacement", 0),
                widget(2, "same", 0),
                widget(3, "same", 1),
                widget(2, "same", 0),
            ],
            invisible: vec![widget(4, "offscreen original", 0)],
            hidden: 1,
        };
        let index = SnapshotLookup::new(&snapshot);
        for previous in [
            widget(1, "offscreen original", 0),
            widget(1, "missing", 0),
            widget(9, "same", 1),
            widget(2, "same", 0),
            widget(4, "offscreen original", 0),
            widget(9, "absent", 0),
        ] {
            let expected = snapshot.find(&previous).map(std::ptr::from_ref);
            let actual = index.find(&previous).map(std::ptr::from_ref);
            assert_eq!(actual, expected, "lookup mismatch: {}", previous.name());
        }
    }
    #[test]
    fn dialog_stability_stable_fast_path_keeps_nonfinite_failures() {
        let mut invalid = widget(1, "nonfinite", 0);
        invalid.rect.min.x = f32::INFINITY;
        invalid.rect.max.x = f32::INFINITY;
        let snapshot = Snapshot {
            rect: Some(egui::Rect::EVERYTHING),
            widgets: vec![invalid],
            invisible: Vec::new(),
            hidden: 0,
        };
        let mut report = Report::default();
        report.stable("fixture", "screen", "1", &snapshot, &snapshot, 1, "idle");
        assert!(
            report
                .findings
                .iter()
                .any(|f| f.component == "Button:nonfinite#0"
                    && f.delta.iter().any(|d| !d.is_finite()))
        );
    }
}
