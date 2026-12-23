//! §1.1249: real App frames without a renderer or native window.
#![cfg(windows)]
use super::phase_c_support::AppTestEnv;
use super::*;
use egui::accesskit;
use std::collections::{BTreeMap, HashSet};
use std::time::Instant;
mod cases_a;
mod cases_b;
mod cases_preferences;
mod cases_stage2_early;
mod cases_stage2_extra;
mod cases_stage2_late;
mod cases_stage2_late_animation;
mod cases_stage2_late_export;
mod cases_stage2_late_more;
mod cases_stage2_late_remaining;
mod cases_stage2_late_viewer;
mod construction;
mod inventory;
mod known;
mod movement;
mod probe;
mod selftest;
mod selftest_footer;
mod selftest_identity;
mod selftest_opening;
mod selftest_order;
mod selftest_probe;
mod selftest_stage2;

// vendor/egui/src/containers/window.rs:104 hashes title.text(), an Option.
fn window(title: &str) -> egui::Id {
    egui::Id::unique(egui::Atoms::new(title).text())
}

struct Case {
    before_frame: Option<fn(&mut App, &egui::Context)>,
    /// Disjoint scroll ranges; all product rows remain rendered.
    scroll_partition: Option<(usize, usize)>,
    name: &'static str,
    reason: Option<&'static str>,
    area: fn() -> egui::Id,
    marker: &'static str,
    open: fn(&mut App, &egui::Context),
    ready: fn(&App) -> bool,
    choices: Vec<Choice>,
    phases: Vec<Phase>,
}
struct Choice {
    role: accesskit::Role,
    text: &'static str,
    occurrence: usize,
    action: ChoiceAction,
}
enum ChoiceAction {
    Click,
    ClickWitness(&'static str),
    Skip(&'static str),
    NotShown(&'static str),
    Combo(&'static [&'static str]),
}
impl Choice {
    fn click_witness(role: accesskit::Role, text: &'static str, witness: &'static str) -> Self {
        Self {
            role,
            text,
            occurrence: 0,
            action: ChoiceAction::ClickWitness(witness),
        }
    }
    fn name(&self) -> String {
        format!("{:?}:{}#{}", self.role, self.text, self.occurrence)
    }
    fn click(role: accesskit::Role, text: &'static str) -> Self {
        Self {
            role,
            text,
            occurrence: 0,
            action: ChoiceAction::Click,
        }
    }
    fn skip(role: accesskit::Role, text: &'static str, reason: &'static str) -> Self {
        Self {
            role,
            text,
            occurrence: 0,
            action: ChoiceAction::Skip(reason),
        }
    }
    fn combo(text: &'static str, items: &'static [&'static str]) -> Self {
        Self {
            role: accesskit::Role::ComboBox,
            text,
            occurrence: 0,
            action: ChoiceAction::Combo(items),
        }
    }
    fn not_shown(role: accesskit::Role, text: &'static str, reason: &'static str) -> Self {
        Self {
            role,
            text,
            occurrence: 0,
            action: ChoiceAction::NotShown(reason),
        }
    }
}
#[derive(Default)]
struct ChoiceCoverage {
    seen: HashSet<String>,
    pressed: HashSet<String>,
}
impl ChoiceCoverage {
    fn validate(&self, case: &str, choices: &[Choice], report: &mut probe::Report) {
        for choice in choices {
            let name = choice.name();
            let issue = match &choice.action {
                ChoiceAction::Click | ChoiceAction::ClickWitness(_) | ChoiceAction::Combo(_)
                    if !self.seen.contains(&name) =>
                {
                    Some("never seen on either screen")
                }
                ChoiceAction::Click | ChoiceAction::ClickWitness(_) | ChoiceAction::Combo(_)
                    if !self.pressed.contains(&name) =>
                {
                    Some("never activated on either screen")
                }
                ChoiceAction::NotShown(reason) if reason.trim().is_empty() => {
                    Some("NotShown requires a reason")
                }
                ChoiceAction::NotShown(_) if self.seen.contains(&name) => {
                    Some("NotShown was visible")
                }
                _ => None,
            };
            if let Some(issue) = issue {
                report.issue(case, "both screens", "choices", &name, 0, issue);
            }
        }
    }
}
struct Phase {
    name: &'static str,
    marker: &'static str,
    apply: fn(&mut App, &egui::Context),
    anchors: Vec<Anchor>,
    exercise_choices: bool,
    idle_frames: usize,
    expect_disabled: Option<&'static str>,
}
enum Anchor {
    Widget(&'static str),
    Footer(&'static str),
    Row(&'static str, &'static str),
    None(&'static str),
}
fn cases() -> Vec<Case> {
    cases_a::cases()
        .into_iter()
        .chain(cases_b::cases())
        .chain(cases_stage2_early::cases())
        .chain(cases_stage2_late::cases())
        .chain(cases_stage2_extra::cases())
        .chain(cases_stage2_late_animation::cases())
        .chain(cases_preferences::cases())
        .collect()
}

#[derive(Clone, Copy)]
struct Screen {
    size: [f32; 2],
    scale: f32,
}
impl Screen {
    fn label(self) -> String {
        format!("{}x{}@{}", self.size[0], self.size[1], self.scale)
    }
    fn input(self, events: Vec<egui::Event>) -> egui::RawInput {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(self.size[0], self.size[1]),
            )),
            events,
            focused: true,
            ..Default::default()
        };
        let root = raw.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
        root.native_pixels_per_point = Some(self.scale);
        root.focused = Some(true);
        raw
    }
}
struct Harness {
    env: AppTestEnv,
    backend: eframe::HeadlessEpiIntegration,
    ctx: egui::Context,
    screen: Screen,
    frame: u64,
    operation: String,
    snapshot: probe::Snapshot,
    popup_widgets: Vec<probe::Widget>,
    popup_snapshots: Vec<(egui::LayerId, probe::Snapshot)>,
    measured: HashSet<egui::Id>,
    seen: HashSet<String>,
    activated: HashSet<String>,
    hidden: usize,
    pressed: usize,
    clicked_parts: HashSet<String>,
    opening: Vec<Option<egui::Vec2>>,
    first_visible: Option<probe::Snapshot>,
    opening_remaining: usize,
    last_click_state: Option<String>,
    checked_positions: Vec<Vec<(egui::Id, egui::Vec2)>>,
    diagnostics: Vec<String>,
    click_baseline: Option<probe::Snapshot>,
    hidden_in_click: bool,
    scroll_ends: BTreeMap<(usize, String), String>,
    timing: [(u64, f64); 6],
    setup_s: f64,
    positions_checked: usize,
    timing_started: Instant,
    timing_kind: usize,
}
// Forward headless callbacks and assemble inert state before each UI pass.
struct FixtureApp<'a> {
    app: &'a mut App,
    prepare: Option<fn(&mut App, &egui::Context)>,
}
impl eframe::App for FixtureApp<'_> {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        eframe::App::raw_input_hook(self.app, ctx, input);
    }
    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        eframe::App::logic(self.app, ctx, frame);
    }
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        instant_accessibility_scroll(ui);
        if let Some(prepare) = self.prepare {
            prepare(self.app, ui.ctx());
        }
        eframe::App::ui(self.app, ui, frame);
    }
    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        eframe::App::output_hook(self.app, ctx, output);
    }
}
fn instant_accessibility_scroll(ui: &egui::Ui) {
    if ui.input(|input| {
        input.events.iter().any(|event| {
            matches!(event, egui::Event::AccessKitActionRequest(request)
            if request.action == accesskit::Action::ScrollDown)
        })
    }) {
        // ScrollDown otherwise inherits PassState's 0.1s default animation.
        // Match ScrollIntoView's instant action and the animation-free harness.
        ui.scroll_with_delta_animation(egui::Vec2::ZERO, egui::style::ScrollAnimation::none());
    }
}
impl Harness {
    fn new(screen: Screen) -> Self {
        let setup_started = Instant::now();
        let mut env = super::typing::fixture();
        env.settings.ui_theme = crate::settings::UiTheme::Light;
        let ctx = egui::Context::default();
        crate::ui_fonts::configure_fonts(&ctx);
        crate::ime_focus::install_ime_input_policy(&ctx);
        // Same begin-pass hook as App startup (lib.rs:2400).
        crate::ui_fullscreen::install_fs_navigator_input_tracking(&ctx);
        ctx.set_theme(egui::Theme::Light);
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        ctx.enable_accesskit();
        let backend = eframe::HeadlessEpiIntegration::new(ctx.clone());
        Self {
            env,
            backend,
            ctx,
            screen,
            frame: 0,
            operation: "open".into(),
            snapshot: probe::Snapshot {
                rect: None,
                widgets: Vec::new(),
                invisible: Vec::new(),
                hidden: 0,
            },
            popup_widgets: Vec::new(),
            popup_snapshots: Vec::new(),
            measured: HashSet::new(),
            seen: HashSet::new(),
            activated: HashSet::new(),
            hidden: 0,
            pressed: 0,
            clicked_parts: HashSet::new(),
            opening: Vec::new(),
            first_visible: None,
            opening_remaining: 5,
            last_click_state: None,
            checked_positions: Vec::new(),
            diagnostics: Vec::new(),
            click_baseline: None,
            hidden_in_click: false,
            scroll_ends: BTreeMap::new(),
            timing: [(0, 0.0); 6],
            setup_s: setup_started.elapsed().as_secs_f64(),
            positions_checked: 0,
            timing_started: Instant::now(),
            timing_kind: 0,
        }
    }
    fn set_operation(&mut self, operation: String) {
        self.timing[self.timing_kind].1 += self.timing_started.elapsed().as_secs_f64();
        self.timing_started = Instant::now();
        self.timing_kind = if operation.starts_with("phase") {
            5
        } else if operation.contains("Scroll") {
            4
        } else if operation.starts_with("click") {
            3
        } else if operation == "idle" {
            1
        } else if operation.starts_with("pointer") {
            2
        } else {
            0
        };
        self.operation = operation;
    }
    fn tick(&mut self, case: &Case, events: Vec<egui::Event>, report: &mut probe::Report) {
        self.frame += 1;
        let output = self.backend.update(
            &mut FixtureApp {
                app: &mut self.env.app,
                prepare: case.before_frame,
            },
            self.screen.input(events),
        );
        self.snapshot = probe::Snapshot::capture(&self.ctx, &output, (case.area)());
        self.diagnostics = output
            .platform_output
            .accesskit_update
            .as_ref()
            .map(|update| {
                update
                    .nodes
                    .iter()
                    .filter(|(_, node)| node.role() == accesskit::Role::Window)
                    .map(|(id, node)| {
                        format!("Window {:?} {:?}", id, node.label().or(node.value()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.diagnostics.extend(self.ctx.viewport(|v| {
            v.prev_pass
                .widgets
                .layer_ids()
                .map(|layer| {
                    format!(
                        "Area {:?} order={:?} widgets={}",
                        layer.id,
                        layer.order,
                        v.prev_pass.widgets.get_layer(layer).count()
                    )
                })
                .collect::<Vec<_>>()
        }));
        if self.opening_remaining > 0
            && self.snapshot.rect.is_some()
            && self
                .snapshot
                .widgets
                .iter()
                .any(|w| w.role != accesskit::Role::GenericContainer && !w.text.is_empty())
        {
            if self.first_visible.is_none() {
                self.first_visible = Some(self.snapshot.clone());
            }
            report.opening(
                case.name,
                &self.screen.label(),
                self.first_visible.as_ref().unwrap(),
                &self.snapshot,
                self.frame,
                "open",
            );
            if self.opening.len() < 4 {
                self.opening.push(self.snapshot.rect.map(|r| r.size()));
            }
            self.opening_remaining -= 1;
        }
        self.popup_widgets.clear();
        self.popup_snapshots.clear();
        let layers = self
            .ctx
            .viewport(|v| v.prev_pass.widgets.layer_ids().collect::<Vec<_>>());
        for layer in layers
            .into_iter()
            .filter(|l| l.order == egui::Order::Foreground)
        {
            let snapshot = probe::Snapshot::capture_layer(&self.ctx, &output, layer);
            self.popup_widgets.extend(snapshot.widgets.iter().cloned());
            self.popup_snapshots.push((layer, snapshot));
        }
        self.timing[self.timing_kind].0 += 1;
        output.drop_without_applying_deltas();
        if (self.ctx.pixels_per_point() - self.screen.scale).abs() > 0.001 {
            self.issue(case, report, "input", "native_pixels_per_point not applied");
        }
        self.hidden = self.hidden.max(self.snapshot.hidden);
        self.measured
            .extend(self.snapshot.widgets.iter().map(|w| w.id));
        self.seen
            .extend(self.snapshot.widgets.iter().map(|w| w.name()));
    }
    fn issue(&self, case: &Case, report: &mut probe::Report, rule: &str, part: &str) {
        report.issue(
            case.name,
            &self.screen.label(),
            rule,
            part,
            self.frame,
            &self.operation,
        );
    }
    fn stable_tick(
        &mut self,
        case: &Case,
        report: &mut probe::Report,
        baseline: &probe::Snapshot,
        rule: &str,
        events: Vec<egui::Event>,
    ) {
        self.tick(case, events, report);
        report.stable(
            case.name,
            &self.screen.label(),
            rule,
            baseline,
            &self.snapshot,
            self.frame,
            &self.operation,
        );
    }
    fn clicked_position(&mut self, case: &Case, report: &mut probe::Report, old: &probe::Widget) {
        if let Some(now) = self.snapshot.find_any(old).cloned() {
            let mut operation = self.operation.clone();
            if !self.snapshot.widgets.iter().any(|w| w.id == now.id) {
                if !self.hidden_in_click {
                    report.issue(
                        case.name,
                        &self.screen.label(),
                        "3",
                        &old.name(),
                        self.frame,
                        "pressed control became hidden",
                    );
                    eprintln!(
                        "movement rule=3 case={} screen={} component={} operation=pressed control became hidden frame={} {}",
                        case.name,
                        self.screen.label(),
                        old.name(),
                        self.frame,
                        movement::explain(
                            self.click_baseline.as_ref().unwrap(),
                            &self.snapshot,
                            old,
                            &now
                        )
                        .1
                    );
                    self.hidden_in_click = true;
                }
            }
            let shift = now.rect.min - old.rect.min;
            if shift.x.abs() > probe::EPSILON || shift.y.abs() > probe::EPSILON {
                let (scroll_end, explanation) = movement::explain(
                    self.click_baseline.as_ref().unwrap(),
                    &self.snapshot,
                    old,
                    &now,
                );
                eprintln!(
                    "movement rule=3 case={} screen={} component={} operation={} frame={} {}",
                    case.name,
                    self.screen.label(),
                    old.name(),
                    self.operation,
                    self.frame,
                    explanation
                );
                if scroll_end {
                    self.scroll_ends.insert(
                        (self.pressed, old.name()),
                        format!(
                            "{} / {} / shift=({:.2},{:.2}) / {}",
                            old.name(),
                            self.operation,
                            shift.x,
                            shift.y,
                            explanation
                        ),
                    );
                    return;
                }
                operation = format!("{} / {}", self.operation, explanation);
            }
            report.compare(
                case.name,
                &self.screen.label(),
                "3",
                &old.name(),
                old.rect,
                now.rect,
                true,
                self.frame,
                &operation,
            );
        } else {
            self.issue(case, report, "3", &format!("missing {}", old.name()));
        }
    }
    fn click(
        &mut self,
        case: &Case,
        report: &mut probe::Report,
        widget: &probe::Widget,
        tracked: &probe::Widget,
    ) -> bool {
        self.click_observing(case, report, widget, tracked, tracked)
    }
    fn click_observing(
        &mut self,
        case: &Case,
        report: &mut probe::Report,
        widget: &probe::Widget,
        tracked: &probe::Widget,
        observer: &probe::Widget,
    ) -> bool {
        let part = format!("{:?} / {}", tracked.id, widget.name());
        if !self.clicked_parts.contains(&part) && self.clicked_parts.len() >= 60 {
            self.issue(case, report, "3", "more than 60 components; split case");
            return false;
        }
        let pos = widget.interact.center();
        if !widget.enabled
            || !widget.interact.is_positive()
            || self.ctx.layer_id_at(pos) != Some(widget.layer)
        {
            self.issue(
                case,
                report,
                "3",
                &format!("not reachable {}", widget.name()),
            );
            return false;
        }
        let old_window = self.snapshot.rect;
        self.click_baseline = Some(self.snapshot.clone());
        self.hidden_in_click = false;
        self.set_operation(format!("click {}", widget.name()));
        self.tick(case, vec![egui::Event::PointerMoved(pos)], report);
        self.clicked_position(case, report, tracked);
        self.tick(case, vec![pointer(pos, true)], report);
        self.clicked_position(case, report, tracked);
        self.tick(case, vec![pointer(pos, false)], report);
        self.clicked_position(case, report, tracked);
        self.last_click_state = None;
        for frame in 0..12 {
            self.tick(case, Vec::new(), report);
            if frame == 0 {
                self.last_click_state = self.snapshot.find_any(observer).map(|w| w.state.clone());
            }
            self.clicked_position(case, report, tracked);
        }
        if let Some(after) = self.snapshot.find_any(tracked) {
            let explanation = movement::explain(
                self.click_baseline.as_ref().unwrap(),
                &self.snapshot,
                tracked,
                after,
            )
            .1;
            report.settled(
                case.name,
                &self.screen.label(),
                &self.operation,
                tracked,
                after,
                old_window,
                self.snapshot.rect,
                &explanation,
            );
        }
        self.pressed += 1;
        self.clicked_parts.insert(part);
        true
    }
}
fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    }
}

impl Harness {
    fn scroll_popup_to(
        &mut self,
        case: &Case,
        report: &mut probe::Report,
        target: &probe::Widget,
        body: &probe::Widget,
    ) {
        let window = self.snapshot.clone();
        let Some(popup) = self
            .popup_snapshots
            .iter()
            .find(|(layer, _)| *layer == target.layer)
            .map(|(_, s)| s.clone())
        else {
            self.issue(case, report, "choices", "missing popup for ScrollIntoView");
            return;
        };
        self.set_operation(format!("popup ScrollIntoView {}", target.name()));
        self.tick(case, vec![scroll_event(target.id)], report);
        for frame in 0..=4 {
            report.stable(
                case.name,
                &self.screen.label(),
                "popup scroll exterior",
                &window,
                &self.snapshot,
                self.frame,
                &self.operation,
            );
            self.clicked_position(case, report, body);
            if let Some((_, current)) = self
                .popup_snapshots
                .iter()
                .find(|(layer, _)| *layer == target.layer)
            {
                let roots = popup.moving_roots(current, target);
                report.stable(
                    case.name,
                    &self.screen.label(),
                    "popup scroll exterior",
                    &outside_scroll(&popup, &roots),
                    &outside_scroll(current, &roots),
                    self.frame,
                    &self.operation,
                );
            } else {
                self.issue(case, report, "choices", "popup disappeared while scrolling");
            }
            if frame < 4 {
                self.tick(case, Vec::new(), report);
            }
        }
    }
    fn scroll_to(&mut self, case: &Case, report: &mut probe::Report, target: &probe::Widget) {
        let baseline = self.snapshot.clone();
        self.set_operation(format!("ScrollIntoView {}", target.name()));
        let event = egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
            action: accesskit::Action::ScrollIntoView,
            target_node: target.id.accesskit_id(),
            target_tree: accesskit::TreeId::ROOT,
            data: None,
        });
        self.tick(case, vec![event], report);
        for frame in 0..=4 {
            let moving = baseline.moving_roots(&self.snapshot, target);
            let before = outside_scroll(&baseline, &moving);
            let current = outside_scroll(&self.snapshot, &moving);
            report.stable(
                case.name,
                &self.screen.label(),
                "scroll exterior",
                &before,
                &current,
                self.frame,
                &self.operation,
            );
            if frame < 4 {
                self.tick(case, Vec::new(), report);
            }
        }
        if !self
            .snapshot
            .widgets
            .iter()
            .any(|w| w.name() == target.name())
        {
            self.issue(
                case,
                report,
                "choices",
                &format!("ScrollIntoView did not reveal {}", target.name()),
            );
        }
        self.check_position(case, report);
    }
    fn check_position(&mut self, case: &Case, report: &mut probe::Report) {
        let position = self.snapshot.position_key();
        if self
            .checked_positions
            .iter()
            .any(|old| same_position(old, &position))
        {
            return;
        }
        self.checked_positions.push(position);
        self.positions_checked += 1;
        let baseline = self.snapshot.clone();
        self.set_operation("idle".into());
        for _ in 0..60 {
            self.stable_tick(case, report, &baseline, "1", Vec::new());
        }
        if let Some(rect) = baseline.rect {
            let points = (0..7)
                .flat_map(|x| {
                    (0..5).map(move |y| {
                        egui::pos2(
                            rect.left() + rect.width() * (x as f32 + 0.5) / 7.0,
                            rect.top() + rect.height() * (y as f32 + 0.5) / 5.0,
                        )
                    })
                })
                .chain(
                    baseline
                        .widgets
                        .iter()
                        .filter(|w| w.clickable && w.enabled)
                        .map(|w| w.interact.center()),
                )
                .chain(std::iter::once(egui::pos2(1.0, 1.0)))
                .collect::<Vec<_>>();
            for point in points {
                self.set_operation(format!("pointer {point:?}"));
                for _ in 0..2 {
                    self.stable_tick(
                        case,
                        report,
                        &baseline,
                        "2",
                        vec![egui::Event::PointerMoved(point)],
                    );
                }
            }
        }
    }
    fn scroll_remaining(&mut self, case: &Case, report: &mut probe::Report) {
        if let Some((part, parts)) = case.scroll_partition {
            self.scroll_partition(case, report, part, parts);
            // Selector changes may filter the list. Retain that state's original
            // lower-boundary idle/hover check as well as the initial position.
            if part != parts - 1
                && case.choices.iter().any(|choice| {
                    matches!(
                        choice.action,
                        ChoiceAction::Click
                            | ChoiceAction::ClickWitness(_)
                            | ChoiceAction::Combo(_)
                    )
                })
            {
                self.scroll_partition(case, report, parts - 1, parts);
            }
            return;
        }
        // Virtual rows have no off-screen node. Scroll their clipped content Ui.
        for body in self.snapshot.scroll_bodies() {
            let mut moved = false;
            let mut stopped = false;
            for _ in 0..1024 {
                // A child's action is processed before ScrollArea::end; the
                // content Ui itself may be registered only when it is dropped.
                let Some(target) = self
                    .snapshot
                    .widgets
                    .iter()
                    .filter(|w| {
                        w.ancestors.contains(&body.id)
                            && !w.text.is_empty()
                            && w.role != accesskit::Role::GenericContainer
                            && w.interact.is_positive()
                    })
                    .max_by(|a, b| a.rect.bottom().total_cmp(&b.rect.bottom()))
                    .cloned()
                else {
                    stopped = true;
                    break;
                };
                let baseline = self.snapshot.clone();
                let position = baseline.position_key();
                self.set_operation(format!("ScrollDown body {:?}", target.id));
                let event = egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
                    action: accesskit::Action::ScrollDown,
                    target_node: target.id.accesskit_id(),
                    target_tree: accesskit::TreeId::ROOT,
                    data: None,
                });
                self.tick(case, vec![event], report);
                for frame in 0..=4 {
                    let roots = baseline.moving_roots(&self.snapshot, &target);
                    report.stable(
                        case.name,
                        &self.screen.label(),
                        "scroll exterior",
                        &outside_scroll(&baseline, &roots),
                        &outside_scroll(&self.snapshot, &roots),
                        self.frame,
                        &self.operation,
                    );
                    if frame < 4 {
                        self.tick(case, Vec::new(), report);
                    }
                }
                if same_position(&position, &self.snapshot.position_key()) {
                    stopped = true;
                    break;
                }
                moved = true;
            }
            if !stopped {
                self.issue(
                    case,
                    report,
                    "choices",
                    "scroll body did not reach its lower boundary",
                );
            }
            if moved {
                self.check_position(case, report);
            }
            for widget in self.snapshot.widgets.iter().chain(&self.snapshot.invisible) {
                if widget.selection && !case.choices.iter().any(|c| widget.matches(c)) {
                    self.issue(
                        case,
                        report,
                        "choices",
                        &format!("unclassified after scrolling {}", widget.name()),
                    );
                }
            }
        }
    }
    fn scroll_partition(
        &mut self,
        case: &Case,
        report: &mut probe::Report,
        part: usize,
        parts: usize,
    ) {
        assert!(part < parts);
        let initial = self.snapshot.clone();
        let mut bodies = initial.scroll_bodies();
        bodies.sort_by(|a, b| b.rect.height().total_cmp(&a.rect.height()));
        let mut handled: Vec<probe::Widget> = Vec::new();
        for body in bodies {
            // Wrapper Uis inside the same content share its scrolling range.
            if handled
                .iter()
                .any(|outer| body.ancestors.contains(&outer.id))
            {
                continue;
            }
            handled.push(body.clone());
            let (start, end) = scroll_range(body.rect.height(), part, parts);
            let rows: Vec<_> = initial
                .widgets
                .iter()
                .chain(&initial.invisible)
                .filter(|w| {
                    w.ancestors.contains(&body.id)
                        && w.role != accesskit::Role::GenericContainer
                        && !w.text.is_empty()
                })
                .collect();
            let mut covered = start;
            for step in 0..1024 {
                let visible = body.interact.height();
                let desired = if step == 0 {
                    start
                } else {
                    (covered + visible * 0.4).min(end)
                };
                let Some(target) = rows.iter().min_by(|a, b| {
                    let distance =
                        |w: &probe::Widget| (w.rect.center().y - body.rect.top() - desired).abs();
                    distance(a).total_cmp(&distance(b))
                }) else {
                    self.issue(
                        case,
                        report,
                        "choices",
                        "scroll partition has no named target",
                    );
                    break;
                };
                let target = self.snapshot.find_any(target).cloned();
                let Some(target) = target else {
                    self.issue(
                        case,
                        report,
                        "choices",
                        "scroll partition target disappeared",
                    );
                    break;
                };
                // Uses the same exterior checks, four settling frames and probe.
                self.scroll_to(case, report, &target);
                let Some(now) = self.snapshot.find_any(&body) else {
                    self.issue(case, report, "choices", "scroll partition body disappeared");
                    break;
                };
                let low = now.interact.top() - now.rect.top();
                let high = now.interact.bottom() - now.rect.top();
                if low > covered + probe::EPSILON {
                    self.issue(case, report, "choices", "gap in scroll partition coverage");
                    break;
                }
                if high >= end - probe::EPSILON {
                    break;
                }
                if high <= covered + probe::EPSILON || step == 1023 {
                    self.issue(
                        case,
                        report,
                        "choices",
                        "scroll partition did not reach its boundary",
                    );
                    break;
                }
                covered = high;
            }
        }
        // A non-scrolling window is still checked once.
        if handled.is_empty() {
            self.check_position(case, report);
        }
    }
    fn combo_samples(
        &mut self,
        case: &Case,
        report: &mut probe::Report,
        widget: &probe::Widget,
        items: &[&str],
    ) {
        if items.len() > 8 {
            self.issue(case, report, "3", "more than eight combo samples");
        }
        let mut samples = items.iter().take(8).copied().collect::<Vec<_>>();
        if samples.len() > 1 && samples[0] == widget.value {
            samples.swap(0, 1);
        }
        for item in samples {
            let Some(body) = self.snapshot.find(&widget).cloned() else {
                break;
            };
            if body.value == item {
                self.issue(
                    case,
                    report,
                    "3",
                    &format!("combo sample already selected {item}"),
                );
                continue;
            }
            if !self.click(case, report, &body, &body) {
                break;
            }
            // combo_box.rs:331 derives exactly this popup Area from its button.
            let popup_id = body.id.with("popup");
            let mut option = self
                .popup_widgets
                .iter()
                .find(|w| w.layer.id == popup_id && w.text == item && w.enabled && w.clickable)
                .cloned();
            if option.is_none() {
                let clipped = self
                    .popup_snapshots
                    .iter()
                    .find(|(layer, _)| layer.id == popup_id)
                    .and_then(|(_, snapshot)| {
                        snapshot
                            .invisible
                            .iter()
                            .find(|w| w.text == item && w.enabled && w.clickable)
                    })
                    .cloned();
                if let Some(clipped) = clipped {
                    self.scroll_popup_to(case, report, &clipped, &body);
                    option = self
                        .popup_widgets
                        .iter()
                        .find(|w| {
                            w.layer.id == popup_id && w.text == item && w.enabled && w.clickable
                        })
                        .cloned();
                }
            }
            if let Some(option) = option {
                let clicked = self.click(case, report, &option, &body);
                if self
                    .last_click_state
                    .as_ref()
                    .is_none_or(|state| *state == body.state)
                {
                    self.issue(
                        case,
                        report,
                        "3",
                        &format!("combo value did not change {}", body.name()),
                    );
                }
                if self.ctx.any_popup_open() {
                    self.issue(case, report, "3", "combo popup did not close");
                } else if clicked
                    && self
                        .last_click_state
                        .as_ref()
                        .is_some_and(|state| *state != body.state)
                {
                    self.activated.insert(widget.name());
                }
            } else {
                self.issue(case, report, "3", &format!("missing combo item {item}"));
                break;
            }
        }
    }
    fn enabled_choices(&self, case: &Case) -> HashSet<String> {
        self.snapshot
            .widgets
            .iter()
            .chain(&self.snapshot.invisible)
            .filter(|w| w.enabled && case.choices.iter().any(|c| w.matches(c)))
            .map(|w| w.name())
            .collect()
    }
    fn choices(&mut self, case: &Case, report: &mut probe::Report) {
        let mut visited = HashSet::new();
        let mut witnessed = self.activated.clone();
        let mut previous = self.enabled_choices(case);
        let mut returns: Vec<(probe::Widget, Option<String>)> = Vec::new();
        let mut attempted_scrolls = HashSet::new();
        loop {
            let mut candidates = Vec::new();
            // Clipping cannot hide a newly added, unaudited selection control.
            for widget in &self.snapshot.invisible {
                if widget.selection
                    && !case.choices.iter().any(|c| widget.matches(c))
                    && visited.insert(widget.name())
                {
                    self.issue(
                        case,
                        report,
                        "choices",
                        &format!("unclassified clipped {}", widget.name()),
                    );
                }
            }
            for widget in &self.snapshot.widgets {
                let choice = case.choices.iter().find(|c| widget.matches(c));
                if widget.selection && choice.is_none() && visited.insert(widget.name()) {
                    self.issue(
                        case,
                        report,
                        "choices",
                        &format!("unclassified {}", widget.name()),
                    );
                }
                if let Some(choice) = choice {
                    if let ChoiceAction::Skip(reason) | ChoiceAction::NotShown(reason) =
                        &choice.action
                    {
                        if reason.trim().is_empty() {
                            self.issue(case, report, "choices", "empty skip reason");
                        }
                        visited.insert(widget.name());
                    } else if widget.enabled
                        && !visited.contains(&action_key(widget))
                        && !witnessed.contains(&widget.name())
                    {
                        candidates.push((widget.clone(), choice));
                    }
                }
            }
            for widget in &self.snapshot.invisible {
                if widget.enabled
                    && !witnessed.contains(&widget.name())
                    && !attempted_scrolls.contains(&(widget.name(), self.pressed))
                {
                    if let Some(choice) = case.choices.iter().find(|c| {
                        widget.matches(c)
                            && matches!(
                                c.action,
                                ChoiceAction::Click
                                    | ChoiceAction::ClickWitness(_)
                                    | ChoiceAction::Combo(_)
                            )
                    }) {
                        candidates.push((widget.clone(), choice));
                    }
                }
            }
            candidates.sort_by_key(|(w, _)| {
                candidate_priority(
                    w,
                    !self.snapshot.widgets.iter().any(|v| v.id == w.id),
                    &previous,
                )
            });
            let Some((widget, choice)) = candidates.into_iter().next() else {
                break;
            };
            if !self.snapshot.widgets.iter().any(|w| w.id == widget.id) {
                attempted_scrolls.insert((widget.name(), self.pressed));
                self.scroll_to(case, report, &widget);
                continue;
            }
            if widget.selected {
                if self.activated.contains(&choice.name()) {
                    visited.insert(action_key(&widget));
                    continue;
                }
                self.issue(
                    case,
                    report,
                    "3",
                    &format!("no alternative before selected {}", widget.name()),
                );
                visited.insert(action_key(&widget));
                continue;
            }
            previous = self.enabled_choices(case);
            visited.insert(action_key(&widget));
            match &choice.action {
                ChoiceAction::ClickWitness(text) => {
                    let observer = self
                        .snapshot
                        .widgets
                        .iter()
                        .chain(&self.snapshot.invisible)
                        .find(|w| w.role == widget.role && w.text == *text && w.occurrence == 0)
                        .cloned();
                    if let Some(observer) = observer {
                        if self.click_observing(case, report, &widget, &widget, &observer) {
                            if self
                                .last_click_state
                                .as_ref()
                                .is_some_and(|state| *state != observer.state)
                            {
                                self.activated.insert(choice.name());
                                witnessed.insert(choice.name());
                            } else {
                                self.issue(
                                    case,
                                    report,
                                    "3",
                                    &format!(
                                        "selection witness did not change {} -> {}",
                                        widget.name(),
                                        observer.name()
                                    ),
                                );
                            }
                        }
                    } else {
                        self.issue(
                            case,
                            report,
                            "choices",
                            &format!("missing selection witness {text} for {}", widget.name()),
                        );
                    }
                }
                ChoiceAction::Click => {
                    if widget.role == accesskit::Role::DisclosureTriangle {
                        returns.push((widget.clone(), None));
                    }
                    if self.click(case, report, &widget, &widget) {
                        if self
                            .last_click_state
                            .as_ref()
                            .is_none_or(|state| *state == widget.state)
                        {
                            self.issue(
                                case,
                                report,
                                "3",
                                &format!("selection did not change {}", widget.name()),
                            );
                        } else {
                            self.activated.insert(choice.name());
                            witnessed.insert(choice.name());
                        }
                    }
                }
                ChoiceAction::Combo(items) => {
                    if items.contains(&widget.value.as_str()) {
                        returns.push((widget.clone(), Some(widget.value.clone())));
                    }
                    self.combo_samples(case, report, &widget, items);
                    if self.activated.contains(&choice.name()) {
                        witnessed.insert(choice.name());
                    }
                }
                ChoiceAction::Skip(_) | ChoiceAction::NotShown(_) => {}
            }
        }
        // Restore children before controls that may hide their rows.
        for (old, value) in returns.into_iter().rev() {
            let current = self.snapshot.find(&old).cloned().or_else(|| {
                self.snapshot
                    .invisible
                    .iter()
                    .find(|w| {
                        w.role == old.role && w.text == old.text && w.occurrence == old.occurrence
                    })
                    .cloned()
            });
            let Some(mut current) = current else {
                self.issue(
                    case,
                    report,
                    "choices",
                    &format!("missing return target {}", old.name()),
                );
                continue;
            };
            if let Some(value) = value {
                if current.value == value {
                    continue;
                }
                if !self.snapshot.widgets.iter().any(|w| w.id == current.id) {
                    self.scroll_to(case, report, &current);
                    if let Some(now) = self.snapshot.find(&current) {
                        current = now.clone();
                    }
                }
                self.combo_samples(case, report, &current, &[value.as_str()]);
            } else if current.state.split('/').nth(2) == Some("Some(true)") {
                if !self.snapshot.widgets.iter().any(|w| w.id == current.id) {
                    self.scroll_to(case, report, &current);
                    if let Some(now) = self.snapshot.find(&current) {
                        current = now.clone();
                    }
                }
                if self.click(case, report, &current, &current)
                    && self
                        .last_click_state
                        .as_ref()
                        .is_none_or(|state| state.split('/').nth(2) != Some("Some(false)"))
                {
                    self.issue(
                        case,
                        report,
                        "3",
                        &format!("disclosure did not close {}", current.name()),
                    );
                }
            } else if current.state.split('/').nth(2) != Some("Some(false)") {
                self.issue(
                    case,
                    report,
                    "choices",
                    &format!("missing expanded state {}", current.name()),
                );
            }
        }
    }
    fn phases(&mut self, case: &Case, report: &mut probe::Report) {
        let mut history = Vec::new();
        for phase in &case.phases {
            self.checked_positions.clear();
            let baseline = self.snapshot.clone();
            // window.rs:700 exports the visible Area as Window; its remembered
            // rect alone can survive a phase's layer-order change.
            let window_role = baseline
                .widgets
                .iter()
                .find(|w| matches!(w.role, accesskit::Role::Window | accesskit::Role::Dialog))
                .map(|w| w.role);
            history.push(baseline.clone());
            self.set_operation(format!("phase {}", phase.name));
            (phase.apply)(&mut self.env, &self.ctx);
            let deadline = self.frame + 120;
            loop {
                self.tick(case, Vec::new(), report);
                let window_present = window_role
                    .is_none_or(|role| self.snapshot.widgets.iter().any(|w| w.role == role));
                if self.snapshot.rect.is_some()
                    && window_present
                    && self.snapshot.marker(phase.marker)
                {
                    break;
                }
                if self.frame >= deadline {
                    self.issue(
                        case,
                        report,
                        "4",
                        &format!("phase area/marker missing {}; requested={:?} area_present={} window_present={} marker_present={}; observed={:?}", phase.marker, (case.area)(), self.snapshot.rect.is_some(), window_present, self.snapshot.marker(phase.marker), self.diagnostics),
                    );
                    break;
                }
            }
            for _ in 0..=12 {
                if let Some(text) = phase.expect_disabled {
                    if !self
                        .snapshot
                        .widgets
                        .iter()
                        .any(|w| w.text == text && !w.enabled)
                    {
                        self.issue(case, report, "4", &format!("expected disabled {text}"));
                    }
                }
                if let (Some(a), Some(b)) = (baseline.rect, self.snapshot.rect) {
                    report.compare(
                        case.name,
                        &self.screen.label(),
                        "4",
                        "window",
                        a,
                        b,
                        true,
                        self.frame,
                        &self.operation,
                    );
                } else {
                    self.issue(case, report, "4", "missing window");
                }
                for anchor in &phase.anchors {
                    if let Anchor::Row(before, after) = anchor {
                        let a = history
                            .iter()
                            .rev()
                            .flat_map(|s| &s.widgets)
                            .find(|w| w.text == *before);
                        let b = self.snapshot.widgets.iter().find(|w| w.text == *after);
                        let name = format!("row: {before} -> {after}");
                        if let (Some(a), Some(b)) = (a, b) {
                            let r = b
                                .rect
                                .translate(egui::vec2(a.rect.left() - b.rect.left(), 0.0));
                            report.compare(
                                case.name,
                                &self.screen.label(),
                                "4",
                                &name,
                                a.rect,
                                r,
                                true,
                                self.frame,
                                &self.operation,
                            );
                        } else {
                            self.issue(case, report, "4", &format!("missing {name}"));
                        }
                        continue;
                    }
                    let (text, footer) = match anchor {
                        Anchor::Widget(text) => (*text, false),
                        Anchor::Footer(text) => (*text, true),
                        Anchor::Row(_, _) => unreachable!(),
                        Anchor::None(reason) => {
                            if reason.is_empty() {
                                self.issue(case, report, "4", "empty anchor reason");
                            }
                            continue;
                        }
                    };
                    let before = baseline.widgets.iter().find(|w| w.text == text);
                    let after = self.snapshot.widgets.iter().find(|w| w.text == text);
                    if let (Some(a), Some(b)) = (before, after) {
                        let mut r = b.rect;
                        if footer {
                            r = r.translate(egui::vec2(a.rect.left() - b.rect.left(), 0.0));
                        }
                        report.compare(
                            case.name,
                            &self.screen.label(),
                            "4",
                            text,
                            a.rect,
                            r,
                            true,
                            self.frame,
                            &self.operation,
                        );
                    } else {
                        self.issue(case, report, "4", &format!("missing phase anchor {text}"));
                    }
                }
                self.tick(case, Vec::new(), report);
            }
            if phase.idle_frames != 0 {
                let baseline = self.snapshot.clone();
                self.set_operation(format!("phase {} idle", phase.name));
                for _ in 0..phase.idle_frames {
                    self.stable_tick(case, report, &baseline, "1", Vec::new());
                    if let Some(text) = phase.expect_disabled {
                        if !self
                            .snapshot
                            .widgets
                            .iter()
                            .any(|w| w.text == text && !w.enabled)
                        {
                            self.issue(case, report, "4", &format!("expected disabled {text}"));
                        }
                    }
                }
            }
            eprintln!(
                "phase hit targets {} / {} / {} / frame {}\n{}",
                case.name,
                self.screen.label(),
                phase.name,
                self.frame,
                phase_hits(&baseline, &self.snapshot)
            );
            if phase.exercise_choices {
                self.choices(case, report);
            }
            self.scroll_remaining(case, report);
        }
    }
    fn run(&mut self, case: &Case, report: &mut probe::Report) {
        self.set_operation("open".into());
        (case.open)(&mut self.env, &self.ctx);
        let deadline = self.frame + 120;
        loop {
            self.tick(case, Vec::new(), report);
            if (case.ready)(&self.env)
                && self.snapshot.rect.is_some()
                && self.snapshot.marker(case.marker)
            {
                break;
            }
            if self.frame >= deadline {
                self.issue(
                    case,
                    report,
                    "ready",
                    &format!("missing ready/area/marker {}; requested={:?} area_present={} marker_present={}; observed={:?}", case.marker, (case.area)(), self.snapshot.rect.is_some(), self.snapshot.marker(case.marker), self.diagnostics),
                );
                return;
            }
        }
        if self.env.modal_dialog_block_reason() != case.reason {
            self.issue(
                case,
                report,
                "reason",
                &format!(
                    "expected {:?}, actual {:?}",
                    case.reason,
                    self.env.modal_dialog_block_reason()
                ),
            );
        }
        for _ in 0..4 {
            self.tick(case, Vec::new(), report);
        }
        if case.scroll_partition.is_none_or(|(part, _)| part == 0) {
            self.check_position(case, report);
        }
        self.choices(case, report);
        self.scroll_remaining(case, report);
        self.phases(case, report);
    }
}

fn scroll_range(height: f32, part: usize, parts: usize) -> (f32, f32) {
    assert!(parts > 0 && part < parts);
    (
        height * part as f32 / parts as f32,
        height * (part + 1) as f32 / parts as f32,
    )
}

#[test]
fn dialog_stability_scroll_partitions_cover_full_content() {
    let registered = cases();
    for prefix in [
        "operation_customize_commands_rows",
        "operation_customize_keyboard_rows",
    ] {
        let partitions: Vec<_> = registered
            .iter()
            .filter(|case| case.name.starts_with(prefix))
            .map(|case| {
                case.scroll_partition
                    .expect("row case needs a scroll range")
            })
            .collect();
        assert_eq!(partitions.len(), 48);
        assert!(partitions.iter().all(|(_, parts)| *parts == 48));
        assert_eq!(
            partitions
                .iter()
                .map(|(part, _)| *part)
                .collect::<std::collections::BTreeSet<_>>(),
            (0..48).collect::<std::collections::BTreeSet<_>>()
        );
    }
    for height in [500.0, 23741.0] {
        let mut boundary = 0.0;
        for part in 0..48 {
            let (start, end) = scroll_range(height, part, 48);
            assert_eq!(start, boundary);
            assert!(end > start);
            boundary = end;
        }
        assert_eq!(boundary, height);
    }
}

fn action_key(widget: &probe::Widget) -> String {
    format!("{} / {}", widget.name(), widget.state)
}

fn same_position(before: &[(egui::Id, egui::Vec2)], after: &[(egui::Id, egui::Vec2)]) -> bool {
    if before.is_empty() || after.is_empty() {
        return before.is_empty() && after.is_empty();
    }
    let shared: Vec<_> = before
        .iter()
        .filter_map(|(id, pos)| {
            after
                .iter()
                .find(|(now_id, _)| now_id == id)
                .map(|(_, now)| (pos, now))
        })
        .collect();
    // Added or removed clipped rows do not create a new scroll position.
    !shared.is_empty() && shared.iter().all(|(old, now)| old == now)
}

fn scroll_event(id: egui::Id) -> egui::Event {
    egui::Event::AccessKitActionRequest(accesskit::ActionRequest {
        action: accesskit::Action::ScrollIntoView,
        target_node: id.accesskit_id(),
        target_tree: accesskit::TreeId::ROOT,
        data: None,
    })
}

fn candidate_priority(
    widget: &probe::Widget,
    hidden: bool,
    previous: &HashSet<String>,
) -> (u8, u8) {
    if widget.selected {
        (3, u8::from(hidden))
    } else if !previous.contains(&widget.name()) {
        (0, u8::from(hidden))
    } else if !hidden {
        (1, 0)
    } else {
        (2, 0)
    }
}

fn prioritize_candidates(candidates: &mut [(probe::Widget, &Choice)], previous: &HashSet<String>) {
    candidates.sort_by_key(|(widget, _)| candidate_priority(widget, false, previous));
}

fn outside_scroll(snapshot: &probe::Snapshot, moving: &[egui::Id]) -> probe::Snapshot {
    let mut outside = snapshot.clone();
    outside
        .widgets
        .retain(|w| !w.ancestors.iter().any(|id| moving.contains(id)));
    outside
}

fn phase_hits(before: &probe::Snapshot, after: &probe::Snapshot) -> String {
    let mut table = String::from(
        "previous component | previous center | current clickable components\n--- | --- | ---\n",
    );
    for old in before
        .widgets
        .iter()
        .filter(|w| w.enabled && w.clickable && !w.text.is_empty())
    {
        let center = old.interact.center();
        let hits = after
            .widgets
            .iter()
            .filter(|w| {
                w.enabled && w.clickable && !w.text.is_empty() && w.interact.contains(center)
            })
            .map(|w| w.name().replace('|', "\\|").replace('\n', "<br>"))
            .collect::<Vec<_>>();
        table.push_str(&format!(
            "{} | {center:?} | {}\n",
            old.name().replace('|', "\\|").replace('\n', "<br>"),
            if hits.is_empty() {
                "(none)".into()
            } else {
                hits.join(", ")
            }
        ));
    }
    table
}

fn run(name: &str) {
    let case = cases()
        .into_iter()
        .find(|c| c.name == name)
        .expect("registered case");
    let mut report = probe::Report::default();
    let mut coverage = ChoiceCoverage::default();
    for screen in [
        Screen {
            size: [1600.0, 900.0],
            scale: 1.0,
        },
        Screen {
            size: [1093.0, 614.0],
            scale: 1.5,
        },
    ] {
        let mut harness = Harness::new(screen);
        harness.run(&case, &mut report);
        harness.set_operation(harness.operation.clone());
        let t = &harness.timing;
        eprintln!(
            "timing case={} screen={} setup_s={:.6} setup_frames=0 open_frames={} open_s={:.6} idle_frames={} idle_s={:.6} hover_frames={} hover_s={:.6} press_frames={} press_s={:.6} scroll_frames={} scroll_s={:.6} phase_frames={} phase_s={:.6} presses={} positions={}",
            case.name,
            screen.label(),
            harness.setup_s,
            t[0].0,
            t[0].1,
            t[1].0,
            t[1].1,
            t[2].0,
            t[2].1,
            t[3].0,
            t[3].1,
            t[4].0,
            t[4].1,
            t[5].0,
            t[5].1,
            harness.pressed,
            harness.positions_checked
        );
        eprintln!(
            "scroll-end case={} screen={} count={} {:?}",
            case.name,
            screen.label(),
            harness.scroll_ends.len(),
            harness.scroll_ends
        );
        coverage.seen.extend(harness.seen.iter().cloned());
        coverage.pressed.extend(harness.activated.iter().cloned());
        let unseen_choices = case
            .choices
            .iter()
            .filter(|c| !harness.seen.contains(&c.name()))
            .count();
        eprintln!(
            "dialog_stability {} / {}: measured={} pressed={} not-visible={} clipped-or-invisible-rects={} opening[4]={:?}",
            case.name,
            screen.label(),
            harness.measured.len(),
            harness.pressed,
            unseen_choices,
            harness.hidden,
            harness.opening
        );
    }
    coverage.validate(case.name, &case.choices, &mut report);
    known::finish(&report, &[case.name]);
}
macro_rules! case_tests {
    ($($test:ident => $name:literal),* $(,)?) => { $(#[test] fn $test() { run($name); })* };
}
case_tests! {
    dialog_stability_help_ask => "help_ask",
    dialog_stability_content_restore_overflow => "content_restore_overflow",
    dialog_stability_content_restore_choices => "content_restore_choices",
    dialog_stability_preferences => "preferences",
    dialog_stability_folder_targets => "folder_targets",
    dialog_stability_thumb_quality => "thumb_quality",
    dialog_stability_favorites_editor => "favorites_editor",
    dialog_stability_smart_folder_editor => "smart_folder_editor",
    dialog_stability_subfolder_expansion_dialog => "subfolder_expansion_dialog",
    dialog_stability_file_organize => "file_organize",
    dialog_stability_tag_editor => "tag_editor",
    dialog_stability_metadata_transfer => "metadata_transfer",
    dialog_stability_fav_add => "fav_add",
    dialog_stability_first_setup => "first_setup",
    dialog_stability_caption_delete => "caption_delete",
    dialog_stability_video_upscale => "video_upscale",
    dialog_stability_video_upscale_choices => "video_upscale_choices",
}
