//! §1.1249: real App frames without a renderer or native window.
#![cfg(windows)]
use super::phase_c_support::AppTestEnv;
use super::*;
use egui::accesskit;
use std::collections::HashSet;
use std::time::Instant;
mod animated;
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
mod delete_many;
mod execution;
mod fixture_text_audit;
mod opening_check;
mod runtime_rules;
mod settled_size;
use runtime_rules::*;
mod growth;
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
mod selftest_review;
mod selftest_runtime;
mod selftest_scroll_fit;
mod selftest_settled_size;
mod selftest_size_return;
mod selftest_stage2;

// vendor/egui/src/containers/window.rs:104 hashes title.text(), an Option.
fn window(title: &str) -> egui::Id {
    egui::Id::unique(egui::Atoms::new(title).text())
}

// Display-only nonexistent sources: never pass these to a worker or commit action.
fn display_path(name: &str) -> std::path::PathBuf {
    std::path::Path::new(r"C:\miv-dialog-fixture").join(name)
}

struct Representative {
    kind: &'static str,
    source: &'static str,
    all: Vec<String>,
    selected: Vec<String>,
    reason: &'static str,
    max_positions: Option<usize>,
    max_hover_centers: Option<usize>,
}

#[derive(Clone)]
struct Case {
    expect_visible: Option<&'static str>,
    exercise: Option<fn(&mut Harness, &Case, &mut probe::Report)>,
    watch_parent: bool,
    execution: Option<execution::Execution>,
    declaration_errors: Vec<String>,
    origin: &'static str,
    opening_group: &'static str,
    combo_displays: Vec<(&'static str, &'static str, ComboExpected)>,
    row_families: Vec<RowFamily>,
    visible_rows: Option<(accesskit::Role, &'static str)>,
    screen_exceptions: Vec<(&'static str, String, &'static str)>,
    before_frame: Option<fn(&mut App, &egui::Context)>,
    ordered_choices: bool,
    position_checks: bool,
    position_owner: Option<&'static str>,
    position_budget: Option<(usize, usize)>,
    representative: Option<fn(&mut App) -> Representative>,
    name: &'static str,
    reason: Option<&'static str>,
    area: fn() -> egui::Id,
    marker: &'static str,
    open: fn(&mut App, &egui::Context),
    ready: fn(&App) -> bool,
    choices: Vec<Choice>,
    phases: Vec<Phase>,
}
#[derive(Clone)]
struct Choice {
    role: accesskit::Role,
    text: &'static str,
    occurrence: usize,
    action: ChoiceAction,
}
#[derive(Clone)]
struct RowFamily {
    may_be_absent: bool,
    role: accesskit::Role,
    prefix: &'static str,
    reason: &'static str,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ComboExpected {
    Value(&'static str),
    WithControl(&'static str, accesskit::Role, &'static str),
}
#[derive(Clone)]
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
    samples: HashSet<(String, String)>,
}
impl ChoiceCoverage {
    fn validate(&self, case: &str, choices: &[Choice], report: &mut probe::Report) {
        for choice in choices {
            let name = choice.name();
            let issue = match &choice.action {
                ChoiceAction::Click | ChoiceAction::ClickWitness(_) | ChoiceAction::Combo(_)
                    if !self.seen.contains(&name) =>
                {
                    Some("never seen on this screen")
                }
                ChoiceAction::Click | ChoiceAction::ClickWitness(_) | ChoiceAction::Combo(_)
                    if !self.pressed.contains(&name) =>
                {
                    Some("never activated on this screen")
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
#[derive(Clone)]
struct Phase {
    allow_width: Option<&'static str>,
    name: &'static str,
    marker: &'static str,
    apply: fn(&mut App, &egui::Context),
    anchors: Vec<Anchor>,
    exercise_choices: bool,
    idle_frames: usize,
    expect_disabled: Option<&'static str>,
    input: Option<egui::Key>,
    expect_visible: Option<&'static str>,
    scroll_before: Option<(accesskit::Role, &'static str)>,
    reveal: Vec<(accesskit::Role, &'static str)>,
    condition: Option<fn(&App, &probe::Snapshot) -> bool>,
}
#[derive(Clone)]
enum Anchor {
    Widget(accesskit::Role, &'static str),
    Footer(accesskit::Role, &'static str),
    Row(accesskit::Role, &'static str, &'static str),
    None(&'static str),
}
fn cases() -> Vec<Case> {
    let mut registered: Vec<Case> = cases_a::cases()
        .into_iter()
        .chain(cases_b::cases())
        .chain(cases_stage2_early::cases())
        .chain(cases_stage2_late::cases())
        .chain(cases_stage2_extra::cases())
        .chain(cases_stage2_late_animation::cases())
        .chain(cases_preferences::cases())
        .flat_map(execution::split)
        .collect();
    let origins: Vec<_> = registered
        .iter()
        .map(|case| (case.name, case.origin))
        .collect();
    let names: Vec<_> = registered.iter().map(|case| case.name).collect();
    for case in &mut registered {
        if names.iter().filter(|&&name| name == case.name).count() != 1 {
            case.declaration_errors
                .push("case name is not unique".into());
        }
        if case.phases.iter().any(|phase| {
            phase
                .allow_width
                .is_some_and(|reason| reason.trim().is_empty())
        }) {
            case.declaration_errors
                .push("empty phase width reason".into());
        }
        case.declaration_errors
            .extend(choice_reason_errors(&case.choices));
        case.declaration_errors
            .extend(row_family_errors(&case.row_families));
        if let Some((role, prefix)) = case.visible_rows {
            if prefix.is_empty()
                || !case
                    .row_families
                    .iter()
                    .any(|family| family.role == role && family.prefix == prefix)
            {
                case.declaration_errors
                    .push("visible row picks require an exact declared family".into());
            }
        }
        let display_errors = combo_display_errors(case);
        case.declaration_errors.extend(display_errors);
        if let Some(error) = position_owner_error(case, &origins) {
            case.declaration_errors.push(error);
        }
        for (screen, name, reason) in &case.screen_exceptions {
            if !["1600x900@1", "1093x614@1.5"].contains(screen)
                || reason.trim().is_empty()
                || !case.choices.iter().any(|choice| choice.name() == *name)
            {
                case.declaration_errors
                    .push(format!("invalid screen exception {screen}: {name}"));
            }
        }
        if case.execution.is_some()
            && case
                .position_budget
                .is_some_and(|(positions, _)| positions > 3)
        {
            case.declaration_errors
                .push("work position budget exceeds three".into());
        }
        if case
            .position_budget
            .is_some_and(|(positions, centers)| positions == 0 || centers < 3)
        {
            case.declaration_errors
                .push("invalid position/hover budget".into());
        }
    }
    let owners: Vec<_> = registered
        .iter()
        // Execution validation checks each screen/stage; siblings use its owner.
        .filter(|case| case.execution.is_none_or(|part| case.name == part.owner))
        .map(|case| (case.name, case.position_owner, case.position_checks))
        .collect();
    for case in &mut registered {
        let part = case
            .name
            .rsplit_once("_part")
            .is_some_and(|(_, tail)| tail.as_bytes().first().is_some_and(u8::is_ascii_digit));
        if (!case.position_checks || part) && case.position_owner.is_none() {
            case.declaration_errors
                .push("idle/hover checks have no declared owner".into());
        }
        if let Some(owner) = case.position_owner.filter(|_| case.execution.is_none()) {
            let active: Vec<_> = owners
                .iter()
                .filter(|(_, declared, active)| *declared == Some(owner) && *active)
                .collect();
            if active.len() != 1 || active.first().is_none_or(|value| value.0 != owner) {
                case.declaration_errors
                    .push(format!("exactly one idle/hover owner required: {owner}"));
            }
        }
    }
    execution::validate(&mut registered);
    registered
}

fn representative_errors(value: &Representative) -> Vec<String> {
    let mut errors = Vec::new();
    if value.all.is_empty() || value.reason.is_empty() || value.source.is_empty() {
        errors.push("representative requires rows, source and reason".into());
    }
    for name in &value.selected {
        if !value.all.contains(name) {
            errors.push(format!("representative row absent: {name}"));
        }
    }
    if value.max_positions == Some(0) || value.max_hover_centers.is_some_and(|n| n < 3) {
        errors.push("invalid representative position/hover budget".into());
    }
    errors
}

fn checked_case(case: &Case) -> Result<&Case, String> {
    if case.declaration_errors.is_empty() {
        Ok(case)
    } else {
        Err(format!(
            "case {} declaration errors:\n{}",
            case.name,
            case.declaration_errors.join("\n")
        ))
    }
}

#[test]
fn dialog_stability_case_declarations() {
    let registered = cases();
    let mut errors: Vec<_> = registered
        .iter()
        .filter_map(|case| checked_case(case).err())
        .collect();
    if !registered.iter().any(|case| case.name == "about") {
        errors.push("about representative owner is missing".into());
    }
    assert!(errors.is_empty(), "{}", errors.join("\n\n"));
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
    delete_opening_frames: usize,
    delete_list_clip: Option<egui::Rect>,
    animated_clock: Option<animated::Clock>,
    fixed_clock: animated::Clock,
    logical_time: f64,
    size_allow_width: Option<&'static str>,
    size_phase_allowed: bool,
    size_epoch: u64,
    size_armed: bool,
    size_trackers: std::collections::HashMap<egui::Id, settled_size::SettledSize>,
    last_parent_rect: Option<egui::Rect>,
    // Drop the display-only nested override before restoring the original destination.
    _display_output_dir_guard: Option<crate::capture::TestOutputDirGuard>,
    _output_dir_guard: crate::capture::TestOutputDirGuard,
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
    combo_selected: HashSet<(String, String)>,
    undeclared: HashSet<String>,
    family_seen: HashSet<(usize, String)>,
    hidden: usize,
    pressed: usize,
    clicked_parts: HashSet<String>,
    opening: Vec<Option<egui::Vec2>>,
    first_visible: Option<probe::Snapshot>,
    first_visible_frame: u64,
    opening_remaining: usize,
    growth_complete: bool,
    last_click_state: Option<String>,
    checked_positions: Vec<Vec<(egui::Id, egui::Vec2)>>,
    diagnostics: Vec<String>,
    sequence_baselines: Option<(probe::Snapshot, probe::Snapshot)>,
    settled_baseline: Option<probe::Snapshot>,
    parent_baseline: Option<probe::Snapshot>,
    click_baseline: Option<probe::Snapshot>,
    hidden_in_click: bool,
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
    time: f64,
    dt: f32,
}
impl eframe::App for FixtureApp<'_> {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        eframe::App::raw_input_hook(self.app, ctx, input);
        input.time = Some(self.time);
        input.input_clock = Some(self.time);
        input.predicted_dt = self.dt;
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
        let output_dir = crate::data_dir::get().join("fixture-capture");
        let output_dir_guard = crate::capture::override_output_dir_for_test(output_dir.clone());
        env.app.dialog_stability_prepare_model_addons();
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
            delete_opening_frames: 0,
            delete_list_clip: None,
            _display_output_dir_guard: None,
            _output_dir_guard: output_dir_guard,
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
            combo_selected: HashSet::new(),
            undeclared: HashSet::new(),
            family_seen: HashSet::new(),
            hidden: 0,
            pressed: 0,
            clicked_parts: HashSet::new(),
            opening: Vec::new(),
            first_visible: None,
            first_visible_frame: 0,
            opening_remaining: 5,
            growth_complete: false,
            last_click_state: None,
            checked_positions: Vec::new(),
            diagnostics: Vec::new(),
            sequence_baselines: None,
            settled_baseline: None,
            parent_baseline: None,
            animated_clock: None,
            fixed_clock: animated::Clock::fixed(),
            logical_time: 0.0,
            size_allow_width: None,
            size_phase_allowed: false,
            size_epoch: 0,
            size_armed: false,
            size_trackers: std::collections::HashMap::new(),
            last_parent_rect: None,
            click_baseline: None,
            hidden_in_click: false,
            timing: [(0, 0.0); 6],
            setup_s: setup_started.elapsed().as_secs_f64(),
            positions_checked: 0,
            timing_started: Instant::now(),
            timing_kind: 0,
        }
    }
    fn set_operation(&mut self, operation: String) {
        self.size_epoch += 1;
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
        let size_pointer_only = events.iter().all(|event| {
            matches!(
                event,
                egui::Event::PointerMoved(_) | egui::Event::PointerGone
            )
        });
        let size_pointer_moved = events.iter().any(|event| {
            matches!(
                event,
                egui::Event::PointerMoved(_) | egui::Event::PointerGone
            )
        });
        let size_hit = if size_pointer_moved {
            settled_size::pointer_hit(&self.snapshot, self.ctx.input(|i| i.pointer.hover_pos()))
        } else {
            None
        };
        let size_input = !events.is_empty();
        let size_wheel = events
            .iter()
            .any(|e| matches!(e, egui::Event::MouseWheel { .. }));
        let (dt, time) = if let Some(clock) = &mut self.animated_clock {
            clock.step()
        } else {
            self.fixed_clock.step()
        };
        self.logical_time = time;
        self.frame += 1;
        let output = self.backend.update(
            &mut FixtureApp {
                app: &mut self.env.app,
                prepare: case.before_frame,
                time: self.logical_time,
                dt: dt as f32,
            },
            self.screen.input(events),
        );
        if self.animated_clock.is_some() {
            // App's first-pass theme application must preserve the configured animation duration.
            for theme in [egui::Theme::Light, egui::Theme::Dark] {
                assert_eq!(
                    self.ctx.style_of(theme).animation_time,
                    egui::Style::default().animation_time
                );
            }
        }
        self.snapshot = probe::Snapshot::capture(&self.ctx, &output, (case.area)());
        self.delete_list_clip = if case.name.starts_with("delete_confirm_many") {
            output.shapes.iter().find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text.contains("\n\n対象:") => {
                    Some(shape.clip_rect)
                }
                _ => None,
            })
        } else {
            None
        };
        delete_many::observe_opening(self, case, report);
        if let Some(clock) = &mut self.animated_clock {
            if let Some(first) = &self.first_visible {
                if self.operation == "open" && !delete_many::extended_opening(case) {
                    clock.witness(first.rect, self.snapshot.rect, self.frame);
                    animated::compare_frame(
                        case,
                        self.screen,
                        clock.start,
                        self.frame,
                        self.logical_time,
                        first,
                        &self.snapshot,
                        "open",
                        report,
                    );
                }
            }
        }
        if self.size_armed {
            if let Some(rect) = self.snapshot.rect {
                let tracker = self
                    .size_trackers
                    .entry((case.area)())
                    .or_insert_with(|| settled_size::SettledSize::new(rect, false, self.frame - 1));
                tracker.begin(
                    self.size_epoch,
                    &self.operation,
                    size_input,
                    size_wheel,
                    self.size_phase_allowed,
                    self.size_allow_width,
                    case.name,
                    &self.screen.label(),
                    report,
                );
                tracker.pointer_input(size_hit.clone(), size_pointer_only, size_pointer_moved);
                tracker.observe(rect, self.frame, size_input);
                tracker.pointer_after(&self.snapshot, self.ctx.input(|i| i.pointer.hover_pos()));
            } else if let Some(tracker) = self.size_trackers.get_mut(&(case.area)()) {
                tracker.finish(case.name, &self.screen.label(), report);
            }
        }
        if self.size_armed && delete_many::extended_opening(case) {
            if let (Some(clock), Some(baseline)) =
                (&mut self.animated_clock, &self.settled_baseline)
            {
                clock.witness(baseline.rect, self.snapshot.rect, self.frame);
                animated::compare_frame(
                    case,
                    self.screen,
                    clock.start,
                    self.frame,
                    self.logical_time,
                    baseline,
                    &self.snapshot,
                    &self.operation,
                    report,
                );
            }
        }
        if let (Some(clock), Some((_, previous))) =
            (&mut self.animated_clock, &self.sequence_baselines)
        {
            clock.witness(previous.rect, self.snapshot.rect, self.frame);
            animated::compare_frame(
                case,
                self.screen,
                clock.start,
                self.frame,
                self.logical_time,
                previous,
                &self.snapshot,
                &self.operation,
                report,
            );
        }
        if let Some((first, previous)) = &self.sequence_baselines {
            compare_sequence_frame(
                report,
                case.name,
                &self.screen.label(),
                first,
                &self.snapshot,
                "sequence initial",
                self.frame,
                &self.operation,
            );
            compare_sequence_frame(
                report,
                case.name,
                &self.screen.label(),
                previous,
                &self.snapshot,
                "sequence previous",
                self.frame,
                &self.operation,
            );
        }
        if case.watch_parent {
            let mut parent = probe::Snapshot::capture(
                &self.ctx,
                &output,
                egui::Id::unique("operation_customize_dialog_v2"),
            );
            parent.restore_widget_info(&self.ctx);
            self.last_parent_rect = parent.rect;
            if self.size_armed {
                if let Some(rect) = parent.rect {
                    let tracker = self
                        .size_trackers
                        .entry(egui::Id::unique("operation_customize_dialog_v2"))
                        .or_insert_with(|| {
                            settled_size::SettledSize::new(rect, true, self.frame - 1)
                        });
                    tracker.begin(
                        self.size_epoch,
                        &self.operation,
                        size_input,
                        size_wheel,
                        self.size_phase_allowed,
                        None,
                        case.name,
                        &self.screen.label(),
                        report,
                    );
                    tracker.pointer_input(size_hit.clone(), size_pointer_only, size_pointer_moved);
                    tracker.observe(rect, self.frame, size_input);
                    tracker.pointer_after(&parent, self.ctx.input(|i| i.pointer.hover_pos()));
                }
            }
            if let Some(before) = &self.parent_baseline {
                if let (Some(a), Some(b)) = (before.rect, parent.rect) {
                    report.compare(
                        case.name,
                        &self.screen.label(),
                        "parent",
                        "window",
                        a,
                        b,
                        false,
                        self.frame,
                        &self.operation,
                    );
                } else {
                    report.issue(
                        case.name,
                        &self.screen.label(),
                        "parent",
                        "window missing",
                        self.frame,
                        &self.operation,
                    );
                }
                for text in ["  OK  ", "キャンセル"] {
                    if let (Some(a), Some(b)) = (
                        anchor_widget(before, accesskit::Role::Button, text),
                        anchor_widget(&parent, accesskit::Role::Button, text),
                    ) {
                        report.compare(
                            case.name,
                            &self.screen.label(),
                            "parent",
                            text,
                            a.rect,
                            b.rect,
                            false,
                            self.frame,
                            &self.operation,
                        );
                    } else {
                        report.issue(
                            case.name,
                            &self.screen.label(),
                            "parent",
                            text,
                            self.frame,
                            "missing parent footer",
                        );
                    }
                }
            } else if parent.rect.is_some()
                && anchor_widget(&parent, accesskit::Role::Button, "  OK  ").is_some()
                && anchor_widget(&parent, accesskit::Role::Button, "キャンセル").is_some()
            {
                self.parent_baseline = Some(parent);
            }
        }
        for (index, family) in case.row_families.iter().enumerate() {
            self.family_seen.extend(
                self.snapshot
                    .widgets
                    .iter()
                    .chain(self.popup_widgets.iter())
                    .filter(|widget| family.matches(widget))
                    .map(|widget| (index, widget.name())),
            );
        }
        audit_choices(
            case,
            &self.snapshot,
            &mut self.undeclared,
            report,
            &self.screen.label(),
            self.frame,
            &self.operation,
        );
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
        let marked_growth = !self.growth_complete
            && known::KNOWN.iter().any(|e| {
                e.case == case.name
                    && e.rule == "opening"
                    && e.opening_growth.is_some()
                    && e.screen.is_none_or(|screen| screen == self.screen.label())
            });
        if (self.opening_remaining > 0 || marked_growth)
            && self.snapshot.rect.is_some()
            && self
                .snapshot
                .widgets
                .iter()
                .any(|w| w.role != accesskit::Role::GenericContainer && !w.text.is_empty())
        {
            if self.first_visible.is_none() {
                self.first_visible_frame = self.frame;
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
            self.opening_remaining = self.opening_remaining.saturating_sub(1);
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
            // Reuse an identical foreground layer already measured above.
            let snapshot = if self
                .snapshot
                .widgets
                .iter()
                .chain(&self.snapshot.invisible)
                .next()
                .is_some_and(|widget| widget.layer == layer)
            {
                self.snapshot.clone()
            } else {
                probe::Snapshot::capture_layer(&self.ctx, &output, layer)
            };
            self.popup_widgets.extend(snapshot.widgets.iter().cloned());
            self.popup_snapshots.push((layer, snapshot));
        }
        for (index, family) in case.row_families.iter().enumerate() {
            self.family_seen.extend(
                self.popup_widgets
                    .iter()
                    .filter(|w| family.matches(w))
                    .map(|w| (index, w.name())),
            );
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
        if let (Some(before), Some(after)) = (
            self.click_baseline
                .as_ref()
                .and_then(|snapshot| snapshot.rect),
            self.snapshot.rect,
        ) {
            compare_window_x(
                report,
                case.name,
                &self.screen.label(),
                before,
                after,
                self.frame,
                &self.operation,
            );
        }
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
        if self.animated_clock.is_none() {
            self.frame += 30; // Separate clicks in the animation-free fixture.
            self.fixed_clock.separate_clicks();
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
        let mut postpress = None;
        for frame in 0..12 {
            self.tick(case, Vec::new(), report);
            if frame == 0 {
                self.last_click_state = self.snapshot.find_any(observer).map(|w| w.state.clone());
            }
            self.clicked_position(case, report, tracked);
            if !case.position_checks {
                if frame == 3 {
                    postpress = Some(self.snapshot.clone());
                }
                if let Some(baseline) = &postpress {
                    report.stable(
                        case.name,
                        &self.screen.label(),
                        "postpress",
                        baseline,
                        &self.snapshot,
                        self.frame,
                        &self.operation,
                    );
                }
            }
        }

        self.last_click_state = self.snapshot.find_any(observer).map(|w| w.state.clone());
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
        if !case.position_checks {
            return;
        }
        let position = self.snapshot.position_key();
        if self
            .checked_positions
            .iter()
            .any(|old| same_position(old, &position))
        {
            return;
        }
        self.checked_positions.push(position);
        let limits = case.representative.map(|make| make(&mut self.env.app));
        let position_limit = case
            .position_budget
            .map(|v| v.0)
            .or_else(|| limits.as_ref().and_then(|v| v.max_positions));
        let hover_limit = case
            .position_budget
            .map(|v| v.1)
            .or_else(|| limits.as_ref().and_then(|v| v.max_hover_centers));
        if position_limit.is_some_and(|limit| self.positions_checked >= limit) {
            eprintln!(
                "omitted case={} kind=static-hover-position total={} pressed=0 omitted=1 names={:?}",
                case.name,
                self.checked_positions.len(),
                self.operation
            );
            return;
        }
        self.positions_checked += 1;
        let baseline = self.snapshot.clone();
        self.set_operation("idle".into());
        for _ in 0..60 {
            self.stable_tick(case, report, &baseline, "1", Vec::new());
        }

        if let Some(rect) = baseline.rect {
            let clickable: Vec<_> = baseline
                .widgets
                .iter()
                .filter(|w| w.clickable && w.enabled)
                .collect();
            let mut indices: Vec<usize> = (0..clickable.len()).collect();
            if let Some(limit) = hover_limit {
                if limit < 3 {
                    self.issue(case, report, "declaration", "hover budget below three");
                    return;
                }
                indices = vec![0, clickable.len().saturating_sub(1)];
                if let Some((index, _)) = clickable
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, w)| w.text.chars().count())
                {
                    indices.push(index);
                }
                indices.retain(|i| *i < clickable.len());
                indices.sort_unstable();
                indices.dedup();
                let omitted: Vec<_> = clickable
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !indices.contains(i))
                    .map(|(_, w)| w.name())
                    .collect();
                eprintln!(
                    "omitted case={} kind=hover-center total={} pressed=0 omitted={} names={:?}",
                    case.name,
                    clickable.len(),
                    omitted.len(),
                    omitted
                );
            }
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
                    indices
                        .iter()
                        .map(|index| clickable[*index].interact.center()),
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
                if self
                    .size_trackers
                    .values()
                    .any(|tracker| !tracker.is_settled())
                {
                    self.stable_tick(case, report, &baseline, "2", Vec::new());
                }
            }
        }
    }
    fn scroll_remaining(&mut self, case: &Case, report: &mut probe::Report) {
        if let Some(declaration) = case.representative {
            let declaration = declaration(&mut self.env.app);
            let errors = representative_errors(&declaration);
            if !errors.is_empty() {
                for error in errors {
                    self.issue(case, report, "declaration", &error);
                }
                return;
            }
            // Both production grids use ui.label(&row.label); licenses use
            // CollapsingHeader. Check the census independently against the UI.
            let matches = |w: &probe::Widget, name: &str| {
                if let Some((text, occurrence)) = name
                    .rsplit_once('#')
                    .and_then(|(text, n)| n.parse::<usize>().ok().map(|n| (text, n)))
                {
                    w.text == text && w.occurrence == occurrence && w.role == accesskit::Role::Label
                } else {
                    w.text == name && w.role == accesskit::Role::DisclosureTriangle
                }
            };
            let observed = declaration
                .all
                .iter()
                .filter(|name| {
                    self.snapshot
                        .widgets
                        .iter()
                        .chain(&self.snapshot.invisible)
                        .filter(|w| matches(w, name))
                        .count()
                        == 1
                })
                .count();
            if observed != declaration.all.len() {
                self.issue(
                    case,
                    report,
                    "representative",
                    &format!(
                        "production census {} != observed {observed}",
                        declaration.all.len()
                    ),
                );
            }
            let mut names = declaration.selected.clone();
            names.push(declaration.all.first().unwrap().clone());
            names.push(declaration.all.last().unwrap().clone());
            let mut visited = HashSet::new();
            for name in names.clone() {
                if !visited.insert(name.clone()) {
                    continue;
                }
                let target = self
                    .snapshot
                    .widgets
                    .iter()
                    .chain(&self.snapshot.invisible)
                    .find(|w| {
                        if let Some((text, occurrence)) = name
                            .rsplit_once('#')
                            .and_then(|(text, n)| n.parse::<usize>().ok().map(|n| (text, n)))
                        {
                            w.text == text
                                && w.occurrence == occurrence
                                && w.role == accesskit::Role::Label
                        } else {
                            w.text == name
                        }
                    })
                    .cloned();
                if let Some(target) = target {
                    // Representative rows keep the same scroll exterior checks.

                    self.scroll_to(case, report, &target);
                } else {
                    self.issue(
                        case,
                        report,
                        "representative",
                        &format!("missing row {name}"),
                    );
                }
            }
            let omitted: Vec<_> = declaration
                .all
                .iter()
                .filter(|n| !declaration.selected.contains(n))
                .collect();
            let pressed = declaration
                .selected
                .iter()
                .filter(|name| {
                    self.activated.iter().any(|activated| {
                        activated
                            .split_once(':')
                            .is_some_and(|(_, tail)| tail == format!("{name}#0"))
                    })
                })
                .count();
            eprintln!(
                "omitted case={} kind={} total={} pressed={} omitted={} sampled={} names={:?} source={} reason={}",
                case.name,
                declaration.kind,
                declaration.all.len(),
                pressed,
                omitted.len(),
                declaration.selected.len(),
                omitted,
                declaration.source,
                declaration.reason
            );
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
                if !case.row_families.is_empty() {
                    self.check_position(case, report);
                    self.choices(case, report);
                }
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
        if samples.len() > 1 && combo_display(case, &widget.name(), samples[0]) == widget.value {
            samples.swap(0, 1);
        }
        for item in samples {
            let Some(body) = self.snapshot.find(&widget).cloned() else {
                self.issue(
                    case,
                    report,
                    "3",
                    &format!("lost combo before sample {item}: {}", widget.name()),
                );
                break;
            };
            if body.value == combo_display(case, &widget.name(), item) {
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
                    let value = self
                        .snapshot
                        .find_any(&body)
                        .map(|current| current.value.as_str());
                    match record_combo_sample(
                        case,
                        &widget.name(),
                        item,
                        value,
                        &self.snapshot,
                        &mut self.combo_selected,
                    ) {
                        Ok(()) => {
                            self.activated.insert(widget.name());
                        }
                        Err(error) => self.issue(case, report, "3", &error),
                    }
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
    fn click_choice(
        &mut self,
        case: &Case,
        report: &mut probe::Report,
        widget: &probe::Widget,
        choice: &Choice,
        returns: &mut Vec<(probe::Widget, Option<String>)>,
    ) {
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
                        if click_state_changed(&observer.state, self.last_click_state.as_deref()) {
                            self.activated.insert(widget.name());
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
                    if !click_state_changed(&widget.state, self.last_click_state.as_deref()) {
                        self.issue(
                            case,
                            report,
                            "3",
                            &format!("selection did not change {}", widget.name()),
                        );
                    } else {
                        self.activated.insert(widget.name());
                    }
                }
            }
            _ => self.issue(
                case,
                report,
                "choices",
                "representative is not a click choice",
            ),
        }
    }
    fn choices(&mut self, case: &Case, report: &mut probe::Report) {
        let mut visited = HashSet::new();
        let mut witnessed = self.activated.clone();
        let mut previous = self.enabled_choices(case);
        let mut returns: Vec<(probe::Widget, Option<String>)> = Vec::new();
        let mut attempted_scrolls = HashSet::new();
        loop {
            let mut candidates = Vec::new();
            for widget in &self.snapshot.widgets {
                let choice = case.choices.iter().find(|c| widget.matches(c));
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
                let hidden = !self.snapshot.widgets.iter().any(|v| v.id == w.id);
                let priority = candidate_priority(w, hidden, &previous);
                if case.ordered_choices {
                    (
                        usize::from(priority.0 != 0),
                        usize::from(w.selected),
                        case.choices.iter().position(|c| w.matches(c)).unwrap(),
                        usize::from(hidden),
                    )
                } else {
                    (priority.0 as usize, priority.1 as usize, 0, 0)
                }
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
                ChoiceAction::Click | ChoiceAction::ClickWitness(_) => {
                    self.click_choice(case, report, &widget, choice, &mut returns);
                    if self.activated.contains(&choice.name()) {
                        witnessed.insert(choice.name());
                    }
                }
                ChoiceAction::Combo(items) => {
                    self.combo_samples(case, report, &widget, items);
                    if let Some(original) = items
                        .iter()
                        .find(|item| combo_display(case, &widget.name(), item) == widget.value)
                    {
                        if self
                            .snapshot
                            .find_any(&widget)
                            .is_none_or(|current| current.value != widget.value)
                        {
                            returns.push((widget.clone(), Some((*original).to_owned())));
                        }
                    }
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
                if current.value == combo_display(case, &old.name(), &value) {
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
    fn reveal_part(
        &mut self,
        case: &Case,
        report: &mut probe::Report,
        role: accesskit::Role,
        text: &str,
    ) {
        let part = self
            .snapshot
            .widgets
            .iter()
            .chain(&self.snapshot.invisible)
            .find(|w| w.role == role && w.text == text)
            .cloned();
        if let Some(part) = part {
            if part.clipped || !self.snapshot.widgets.iter().any(|w| w.id == part.id) {
                self.scroll_to(case, report, &part);
            }
        } else {
            self.issue(
                case,
                report,
                "phase-visible",
                &format!("missing phase target: {text}"),
            );
        }
    }
    fn restore_phase_scroll(
        &mut self,
        case: &Case,
        report: &mut probe::Report,
        origin: &probe::Snapshot,
    ) {
        let mut bodies = origin.scroll_bodies();
        bodies.sort_by_key(|body| std::cmp::Reverse(body.ancestors.len()));
        for body in bodies {
            let Some(now) = self.snapshot.find_any(&body).cloned() else {
                self.issue(
                    case,
                    report,
                    "phase-visible",
                    "missing scroll body on return",
                );
                continue;
            };
            let delta = body.rect.min - now.rect.min;
            if delta.x.abs() <= probe::EPSILON && delta.y.abs() <= probe::EPSILON {
                continue;
            }
            let before = self.snapshot.clone();
            let wheel = |phase, delta| egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta,
                phase,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            };
            // wheel_state.rs:126-175: a touch sequence applies point deltas without smoothing.
            self.set_operation("restore phase scroll".into());
            self.tick(
                case,
                vec![
                    egui::Event::PointerMoved(now.interact.center()),
                    wheel(egui::TouchPhase::Start, egui::Vec2::ZERO),
                    wheel(egui::TouchPhase::Move, delta),
                ],
                report,
            );
            for frame in 0..=4 {
                let roots = before.moving_roots(&self.snapshot, &now);
                report.stable(
                    case.name,
                    &self.screen.label(),
                    "scroll exterior",
                    &outside_scroll(&before, &roots),
                    &outside_scroll(&self.snapshot, &roots),
                    self.frame,
                    &self.operation,
                );
                if frame < 4 {
                    let events = if frame == 0 {
                        vec![
                            wheel(egui::TouchPhase::End, egui::Vec2::ZERO),
                            egui::Event::PointerGone,
                        ]
                    } else {
                        Vec::new()
                    };
                    self.tick(case, events, report);
                }
            }
        }
        for (id, position) in origin.position_key() {
            if !self.snapshot.position_key().iter().any(|(now, current)| {
                *now == id
                    && (current.x - position.x).abs() <= probe::EPSILON
                    && (current.y - position.y).abs() <= probe::EPSILON
            }) {
                self.issue(
                    case,
                    report,
                    "phase-visible",
                    &format!("phase scroll position not restored: {id:?}"),
                );
            }
        }
    }
    fn phases(&mut self, case: &Case, report: &mut probe::Report) {
        let mut history = Vec::new();
        for phase in &case.phases {
            self.checked_positions.clear();
            if let Some((role, text)) = phase.scroll_before {
                self.reveal_part(case, report, role, text);
            }
            let baseline = self.snapshot.clone();
            // window.rs:700 exports the visible Area as Window; its remembered
            // rect alone can survive a phase's layer-order change.
            let window_role = baseline
                .widgets
                .iter()
                .find(|w| matches!(w.role, accesskit::Role::Window | accesskit::Role::Dialog))
                .map(|w| w.role);
            if phase_evidence(phase, &self.env, &baseline) {
                self.issue(
                    case,
                    report,
                    "4",
                    &format!("phase evidence already present before {}", phase.name),
                );
            }
            history.push(baseline.clone());
            self.size_allow_width = phase.allow_width;
            self.size_phase_allowed = phase.input.is_none();
            self.set_operation(format!("phase {}", phase.name));
            (phase.apply)(&mut self.env, &self.ctx);
            let deadline = self.frame + 120;
            let mut input = phase
                .input
                .map(|key| {
                    vec![
                        egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                        egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: false,
                            repeat: false,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                })
                .unwrap_or_default();
            loop {
                self.tick(case, std::mem::take(&mut input), report);
                let window_present = window_role
                    .is_none_or(|role| self.snapshot.widgets.iter().any(|w| w.role == role));
                if self.snapshot.rect.is_some()
                    && window_present
                    && phase.condition.map_or_else(
                        || phase_marker_changed(&baseline, &self.snapshot, phase.marker),
                        |condition| {
                            // Visibility expectations report clipping separately from state readiness.
                            (self.snapshot.marker(phase.marker) || phase.expect_visible.is_some())
                                && condition(&self.env, &self.snapshot)
                        },
                    )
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
            for frame in 0..=12 {
                if !phase_evidence(phase, &self.env, &self.snapshot) {
                    self.issue(
                        case,
                        report,
                        "4",
                        "phase evidence lost during confirmation frames",
                    );
                }
                if frame == 4 {
                    if let Some(text) = phase.expect_visible {
                        if !self
                            .snapshot
                            .widgets
                            .iter()
                            .any(|w| w.text.contains(text) && !w.clipped)
                        {
                            self.issue(
                                case,
                                report,
                                "4",
                                &format!("押した後に出た確認が見えない: {text}"),
                            );
                        }
                    }
                }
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
                        phase.input.is_none(),
                        self.frame,
                        &self.operation,
                    );
                } else {
                    self.issue(case, report, "4", "missing window");
                }
                for anchor in &phase.anchors {
                    if let Anchor::Row(role, before, after) = anchor {
                        let a = history
                            .iter()
                            .rev()
                            .find_map(|snapshot| anchor_widget(snapshot, *role, before));
                        let b = anchor_widget(&self.snapshot, *role, after);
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
                    let (role, text, footer) = match anchor {
                        Anchor::Widget(role, text) => (*role, *text, false),
                        Anchor::Footer(role, text) => (*role, *text, true),
                        Anchor::Row(_, _, _) => unreachable!(),
                        Anchor::None(reason) => {
                            if reason.is_empty() {
                                self.issue(case, report, "4", "empty anchor reason");
                            }
                            continue;
                        }
                    };
                    let before = anchor_widget(&baseline, role, text);
                    let after = anchor_widget(&self.snapshot, role, text);
                    if let (Some(a), Some(b)) = (before, after) {
                        let shift = b.rect.min - a.rect.min;
                        if shift.x.abs() > probe::EPSILON || shift.y.abs() > probe::EPSILON {
                            let (scroll_end, explanation) =
                                movement::explain(&baseline, &self.snapshot, a, b);
                            eprintln!(
                                "movement rule=4 case={} screen={} component={} operation={} frame={} {}",
                                case.name,
                                self.screen.label(),
                                text,
                                self.operation,
                                self.frame,
                                explanation
                            );
                            if scroll_end {
                                continue;
                            }
                        }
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
            self.size_allow_width = None;
            self.size_phase_allowed = false;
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
            if case.row_families.is_empty() {
                self.scroll_remaining(case, report);
            } else {
                // Transition comparisons finish before any visibility scroll.
                let origin = self.snapshot.clone();
                let targets = if phase.reveal.is_empty() {
                    phase
                        .anchors
                        .iter()
                        .rev()
                        .find_map(|anchor| match anchor {
                            Anchor::Widget(role, text) | Anchor::Row(role, _, text) => {
                                Some((*role, *text))
                            }
                            _ => None,
                        })
                        .into_iter()
                        .collect()
                } else {
                    phase.reveal.clone()
                };
                if targets.is_empty() {
                    self.issue(case, report, "4", "phase has no visibility target");
                }
                for (role, text) in targets {
                    self.reveal_part(case, report, role, text);
                    for _ in 0..4 {
                        self.tick(case, Vec::new(), report);
                    }
                    let visible = self.snapshot.clone();
                    for _ in 0..12 {
                        self.stable_tick(case, report, &visible, "phase-visible", Vec::new());
                        if !self
                            .snapshot
                            .widgets
                            .iter()
                            .any(|w| w.role == role && w.text == text && !w.clipped)
                        {
                            self.issue(
                                case,
                                report,
                                "phase-visible",
                                &format!("phase target not visible: {text}"),
                            );
                        }
                    }
                }
                self.restore_phase_scroll(case, report, &origin);
            }
        }
    }
    fn opening_growth(&mut self, case: &Case, report: &mut probe::Report) {
        let expected = known::KNOWN
            .iter()
            .find(|e| {
                e.case == case.name
                    && e.rule == "opening"
                    && e.screen.is_none_or(|screen| screen == self.screen.label())
            })
            .and_then(|e| e.opening_growth);
        let Some(expected) = expected else {
            return;
        };
        let Some(first) = self.first_visible.as_ref().and_then(|s| s.rect) else {
            self.issue(case, report, "opening-growth", "missing first window");
            return;
        };
        let mut growth = growth::Growth::new(first, expected);
        let first_frame = self.first_visible_frame;
        let mut done = false;
        while self.frame - first_frame < 60 {
            if let Some(now) = self.snapshot.rect {
                if growth.observe(now) {
                    done = true;
                    break;
                }
            }
            if self.frame - first_frame + 1 >= 60 {
                break;
            }
            self.tick(case, Vec::new(), report);
        }
        self.growth_complete = true;
        eprintln!(
            "opening-growth case={} screen={} first={:?} last={:?} total={:.2} frames={}",
            case.name,
            self.screen.label(),
            first,
            growth.last,
            growth.total(),
            self.frame - first_frame + 1
        );
        if !done || !growth.valid() {
            self.issue(
                case,
                report,
                "opening-growth",
                "nonsettling, excessive or stale opening growth",
            );
        }
    }
    fn run(&mut self, case: &Case, report: &mut probe::Report) {
        delete_many::prepare_previous(self, case);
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
        if delete_many::extended_opening(case) {
            // Finish exactly at visible frame 12, without waiting away any later movement.
            let deadline = self.frame + 120;
            while self.opening_remaining != 0 && self.frame < deadline {
                self.tick(case, Vec::new(), report);
            }
            if self.opening_remaining != 0 {
                self.issue(
                    case,
                    report,
                    "opening",
                    "12 visible opening frames were not reached",
                );
            }
            if let (Some(first), Some(last)) = (
                self.first_visible.as_ref().and_then(|s| s.rect),
                self.snapshot.rect,
            ) {
                eprintln!(
                    "delete-opening case={} screen={} first={first:?} last={last:?} edges=[{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}]",
                    case.name,
                    self.screen.label(),
                    last.left() - first.left(),
                    last.top() - first.top(),
                    last.right() - first.right(),
                    last.bottom() - first.bottom(),
                    last.width() - first.width(),
                    last.height() - first.height()
                );
            }
            delete_many::hold_after_opening(self, case, report);
        } else {
            if self.animated_clock.is_some() {
                self.settle_animated_opening(case, report);
            }
            self.opening_growth(case, report);
            let settled = self.growth_complete.then(|| self.snapshot.clone());
            for _ in 0..4 {
                self.tick(case, Vec::new(), report);
                if let Some(baseline) = &settled {
                    report.stable(
                        case.name,
                        &self.screen.label(),
                        "1",
                        baseline,
                        &self.snapshot,
                        self.frame,
                        "after opening-growth",
                    );
                }
            }
        }
        self.size_armed = true;
        if let Some(rect) = self.snapshot.rect {
            self.size_trackers.insert(
                (case.area)(),
                settled_size::SettledSize::new(rect, false, self.frame),
            );
        }
        if case.watch_parent {
            if let Some(rect) = self.last_parent_rect {
                self.size_trackers.insert(
                    egui::Id::unique("operation_customize_dialog_v2"),
                    settled_size::SettledSize::new(rect, true, self.frame),
                );
            }
        }
        self.settled_baseline = Some(self.snapshot.clone());
        if case.name.starts_with("delete_confirm_many") {
            delete_many::log_size(self, case, "open");
        }
        self.check_position(case, report);
        if case.representative.is_some() {
            self.scroll_remaining(case, report);
        }
        if let Some(text) = case.expect_visible {
            if !self
                .snapshot
                .widgets
                .iter()
                .any(|w| w.text.contains(text) && !w.clipped)
            {
                self.issue(case, report, "expect_visible", text);
            }
        }
        if let Some((role, prefix)) = case.visible_rows {
            let mut rows: Vec<_> = self
                .snapshot
                .widgets
                .iter()
                .filter(|widget| representative_row(case, widget, role, prefix))
                .cloned()
                .collect();
            rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
            if rows.first().is_none_or(|row| {
                !self
                    .snapshot
                    .scroll_bodies()
                    .iter()
                    .any(|body| row.ancestors.contains(&body.id))
            }) {
                self.issue(
                    case,
                    report,
                    "choices",
                    "representative list must fill its scrolling viewport",
                );
            }
            if rows.len() < 3 {
                self.issue(
                    case,
                    report,
                    "choices",
                    "fewer than three visible representative rows",
                );
            } else {
                for index in 0..3 {
                    // Re-read after each edit pane change; bottom is tested first.
                    rows = self
                        .snapshot
                        .widgets
                        .iter()
                        .filter(|widget| representative_row(case, widget, role, prefix))
                        .cloned()
                        .collect();
                    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
                    if rows.len() < 3 {
                        self.issue(
                            case,
                            report,
                            "choices",
                            "fewer than three eligible representative rows",
                        );
                        break;
                    }
                    let picked = match index {
                        0 => rows.last(),
                        1 => rows.get(rows.len() / 2),
                        _ => rows.first(),
                    }
                    .cloned();
                    if let Some(current) = picked {
                        let fallback = Choice::click(current.role, "");
                        let declared = case.choices.iter().find(|choice| current.matches(choice));
                        let choice = declared.unwrap_or(&fallback);
                        let mut returns = Vec::new();
                        self.click_choice(case, report, &current, choice, &mut returns);
                    } else {
                        self.issue(
                            case,
                            report,
                            "3",
                            "no visible representative row before click",
                        );
                    }
                }
            }
        }

        if let Some(exercise) = case.exercise {
            exercise(self, case, report);
        }
        if case.name.starts_with("operation_customize_width_") {
            return;
        }
        self.choices(case, report);
        if case.row_families.is_empty() {
            self.scroll_remaining(case, report);
        }
        self.phases(case, report);
        if !case.row_families.is_empty() {
            self.scroll_remaining(case, report);
        }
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

// All scenes currently opt in; keep any future bounded run selection here.
fn run(name: &str) {
    let mut registered = cases();
    registered.sort_by_key(|case| case.name);
    let case = registered
        .iter()
        .find(|c| c.name == name)
        .cloned()
        .expect("registered case");
    let case = checked_case(&case).unwrap_or_else(|errors| panic!("{errors}"));
    let mut report = probe::Report::default();
    let screens = execution::run_screens(case.origin).unwrap_or_else(|| {
        vec![
            Screen {
                size: [1600.0, 900.0],
                scale: 1.0,
            },
            Screen {
                size: [1093.0, 614.0],
                scale: 1.5,
            },
        ]
        .into_iter()
        .enumerate()
        .collect()
    });
    eprintln!(
        "animated-mode case={} full={}",
        case.name,
        animated::full_mode()
    );
    for (index, screen) in screens {
        if case.execution.is_some_and(|part| {
            part.screen
                .map_or((screen.scale > 1.0) != part.small, |wanted| index != wanted)
        }) {
            continue;
        }
        if let Some(part) = case.execution {
            eprintln!(
                "work-owner case={} owner={} screen={} stage={:?}",
                case.name,
                part.owner,
                screen.label(),
                part.stage
            );
        }
        for &start in animated::starts(case.origin, screen) {
            // Each wheel unit/location starts with a fresh fixture, so prior growth cannot mask it.
            for (wheel_index, case) in delete_many::variants(case).into_iter().enumerate() {
                let mut harness = Harness::new(screen);
                harness.configure_display_defaults(&case);
                if execution::width_screens(case.origin).is_some()
                    || (case.name.starts_with("delete_confirm_many") && start < 6)
                {
                    harness.enable_animated_clock(start);
                    eprintln!(
                        "animation-run case={} screen={} start={start}",
                        case.name,
                        screen.label()
                    );
                }
                if let Some(owner) = case.position_owner {
                    eprintln!(
                        "position-owner case={} screen={} owner={} idle_hover={} budget={:?}",
                        case.name,
                        screen.label(),
                        owner,
                        case.position_checks,
                        case.position_budget
                    );
                }
                harness.run(&case, &mut report);
                for _ in 0..2 {
                    if harness
                        .size_trackers
                        .values()
                        .all(|tracker| tracker.is_settled())
                    {
                        break;
                    }
                    harness.tick(&case, Vec::new(), &mut report);
                }
                for tracker in harness.size_trackers.values_mut() {
                    tracker.finish(case.name, &screen.label(), &mut report);
                }
                if let Some(clock) = &harness.animated_clock {
                    animated::result(
                        "sequence",
                        case.name,
                        screen,
                        start,
                        clock.first_change,
                        harness.snapshot.rect.map(|r| r.width()),
                    );
                }
                harness.set_operation(harness.operation.clone());
                let t = &harness.timing;
                eprintln!(
                    "timing case={} screen={} setup_s={:.6} setup_frames=0 open_frames={} open_s={:.6} idle_frames={} idle_s={:.6} hover_frames={} hover_s={:.6} press_frames={} press_s={:.6} scroll_frames={} scroll_s={:.6} phase_frames={} phase_s={:.6} presses={} positions={} clock_start={}",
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
                    harness.positions_checked,
                    start
                );
                let mut coverage = ChoiceCoverage::default();
                coverage.seen.extend(harness.seen.iter().cloned());
                coverage.pressed.extend(harness.activated.iter().cloned());
                coverage
                    .samples
                    .extend(harness.combo_selected.iter().cloned());
                for (screen_name, name, _) in &case.screen_exceptions {
                    if *screen_name == screen.label() && coverage.pressed.contains(name) {
                        report.issue(
                            case.name,
                            &screen.label(),
                            "choices",
                            name,
                            harness.frame,
                            "stale screen exception: control was activated",
                        );
                    }
                }
                let mut choices = case.choices.clone();
                choices.retain(|choice| {
                    !case.screen_exceptions.iter().any(|(label, name, reason)| {
                        *label == screen.label()
                            && *name == choice.name()
                            && !reason.trim().is_empty()
                    })
                });
                coverage.validate_on_screen(case.name, &screen.label(), &choices, &mut report);

                let unseen_choices = case
                    .choices
                    .iter()
                    .filter(|c| !harness.seen.contains(&c.name()))
                    .count();
                if case.watch_parent && harness.parent_baseline.is_none() {
                    report.issue(
                        case.name,
                        &screen.label(),
                        "parent",
                        "parent never found",
                        harness.frame,
                        "watch_parent",
                    );
                }
                report_row_families(
                    &case,
                    &harness.family_seen,
                    &harness.activated,
                    &screen.label(),
                    &mut report,
                );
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
                let opening_baseline = harness.settled_baseline.clone();
                drop(harness);
                if wheel_index == 0
                    && start == animated::starts(case.origin, screen)[0]
                    && animated::owns_opening(&registered, &case, screen)
                {
                    if let Some(baseline) = opening_baseline {
                        animated::audit_opening(&case, screen, &baseline, &mut report);
                    } else {
                        report.issue(
                            case.name,
                            &screen.label(),
                            "animated-opening",
                            "opening baseline missing",
                            0,
                            "open",
                        );
                    }
                }
            }
        }
    }
    animated::print_comparisons(&report);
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
